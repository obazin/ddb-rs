//! The duckdb CLI as ddb-rs runs it: the catalog it reads, the read-only and
//! no-file-access guarantees, the row limit and cancellation.

mod support;

use std::thread;
use std::time::{Duration, Instant};

use ddb_rs::catalog::{
    RelationDetails, RelationKind, RelationName, STARTUP_STATEMENT, Startup, details_statement,
};
use ddb_rs::duckdb_cli::{DuckdbCli, QueryError};
use ddb_rs::query_output::Cell;
use ddb_rs::runner::{Runner, Slot};
use ddb_rs::sql::{self, Sort, SortDirection};
use support::{duckdb_executable, fixture};

fn cli(fixture: &support::Fixture) -> DuckdbCli {
    DuckdbCli::new(duckdb_executable(), fixture.path())
}

fn products() -> RelationName {
    RelationName {
        schema: "main".into(),
        name: "products".into(),
    }
}

#[test]
fn the_catalog_lists_the_tables_and_views_of_every_schema() {
    let fixture = fixture();
    let startup =
        Startup::from_output(&cli(&fixture).run(STARTUP_STATEMENT, usize::MAX).unwrap()).unwrap();
    assert!(
        startup.version.starts_with('v'),
        "version: {}",
        startup.version
    );
    assert_eq!(startup.database_name, "explore");
    let names: Vec<String> = startup
        .catalog
        .relations
        .iter()
        .map(|relation| relation.name.display())
        .collect();
    assert_eq!(
        names,
        ["archive.odd \"name\"", "main.products", "main.plentiful"]
    );
    let products = &startup.catalog.relations[1];
    assert_eq!(products.kind, RelationKind::Table);
    assert_eq!(products.estimated_rows, Some(450));
    assert_eq!(products.column_count, 4);
    assert_eq!(products.comment.as_deref(), Some("what the shop sells"));
    assert_eq!(startup.catalog.relations[2].kind, RelationKind::View);
}

#[test]
fn details_give_columns_constraints_and_indexes() {
    let fixture = fixture();
    let output = cli(&fixture)
        .run(&details_statement(&products()), usize::MAX)
        .unwrap();
    let details = RelationDetails::from_output(&output).unwrap();
    let columns: Vec<(&str, &str, bool)> = details
        .columns
        .iter()
        .map(|column| {
            (
                column.name.as_str(),
                column.data_type.as_str(),
                column.nullable,
            )
        })
        .collect();
    assert_eq!(
        columns,
        [
            ("id", "INTEGER", false),
            ("name", "VARCHAR", false),
            ("stock", "INTEGER", true),
            ("category", "VARCHAR", true)
        ]
    );
    assert_eq!(details.columns[3].default.as_deref(), Some("'none'"));
    assert!(details.is_primary_key("id"));
    assert_eq!(details.indexes.len(), 1);
    assert_eq!(details.indexes[0].name, "products_stock");
}

#[test]
fn an_oddly_named_relation_reads_like_any_other() {
    let fixture = fixture();
    let relation = RelationName {
        schema: "archive".into(),
        name: "odd \"name\"".into(),
    };
    let output = cli(&fixture)
        .run(&sql::page_statement(&relation, None, 10, 0), usize::MAX)
        .unwrap();
    let rows = &output.last().unwrap().rows;
    assert_eq!(rows[0][0], Cell::Text("two\nlines".into()));
    assert!(matches!(&rows[0][1], Cell::Nested(_)));
    assert!(matches!(&rows[0][2], Cell::Nested(_)));
}

#[test]
fn a_sorted_page_comes_in_order() {
    let fixture = fixture();
    let sort = Sort {
        column: "stock".into(),
        direction: SortDirection::Descending,
    };
    let output = cli(&fixture)
        .run(
            &sql::page_statement(&products(), Some(&sort), 5, 0),
            usize::MAX,
        )
        .unwrap();
    let set = output.last().unwrap();
    let stocks: Vec<u64> = set
        .rows
        .iter()
        .map(|row| set.cell(row, "stock").unwrap().as_unsigned().unwrap())
        .collect();
    assert_eq!(stocks.len(), 5);
    assert!(
        stocks.windows(2).all(|pair| pair[0] >= pair[1]),
        "{stocks:?}"
    );
}

#[test]
fn a_statement_that_writes_is_refused() {
    let fixture = fixture();
    for statement in [
        "CREATE TABLE intruder(x INTEGER)",
        "INSERT INTO products VALUES (999, 'x', 1, NULL)",
        "DROP TABLE products",
    ] {
        match cli(&fixture).run(statement, usize::MAX) {
            Err(QueryError::Database(message)) => {
                assert!(message.contains("read-only"), "{statement}: {message}")
            }
            other => panic!("{statement} gave {other:?}"),
        }
    }
    let count = cli(&fixture)
        .run("SELECT count(*) AS n FROM products", usize::MAX)
        .unwrap();
    let set = count.last().unwrap();
    assert_eq!(
        set.cell(&set.rows[0], "n").unwrap().as_unsigned(),
        Some(450)
    );
}

#[test]
fn the_file_system_is_out_of_reach() {
    let fixture = fixture();
    let target = fixture.folder().join("leak.csv");
    let other = fixture.folder().join("other.duckdb");
    for statement in [
        format!("COPY products TO '{}'", target.display()),
        format!("ATTACH '{}' AS other", other.display()),
        format!("SELECT * FROM read_csv('{}')", fixture.path().display()),
        "SET enable_external_access = true".to_string(),
        ".shell touch shell-was-here".to_string(),
    ] {
        assert!(
            cli(&fixture).run(&statement, usize::MAX).is_err(),
            "{statement} ran"
        );
    }
    assert!(!target.exists());
    assert!(!other.exists());
}

#[test]
fn the_row_limit_stops_a_huge_result_early() {
    let fixture = fixture();
    let started = Instant::now();
    let output = cli(&fixture)
        .run("SELECT * FROM range(100000000)", 5)
        .unwrap();
    assert!(output.truncated);
    assert_eq!(output.last().unwrap().rows.len(), 5);
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "took {:?}",
        started.elapsed()
    );
}

#[test]
fn a_database_error_carries_duckdbs_message() {
    let fixture = fixture();
    match cli(&fixture).run("SELECT * FROM nowhere", usize::MAX) {
        Err(QueryError::Database(message)) => assert!(message.contains("nowhere"), "{message}"),
        other => panic!("gave {other:?}"),
    }
}

#[test]
fn a_cancelled_query_reports_cancelled() {
    let fixture = fixture();
    let query = cli(&fixture)
        .start("SELECT count(*) FROM range(100000000000) a", usize::MAX)
        .unwrap();
    let cancel = query.cancel_handle();
    let canceller = thread::spawn(move || {
        thread::sleep(Duration::from_millis(200));
        cancel.cancel();
    });
    assert_eq!(query.finish(), Err(QueryError::Cancelled));
    canceller.join().unwrap();
}

#[test]
fn a_missing_cli_says_how_to_name_one() {
    let fixture = fixture();
    let missing = DuckdbCli::new("/nonexistent/duckdb", fixture.path());
    match missing.run("SELECT 1", usize::MAX) {
        Err(QueryError::Launch(message)) => assert!(message.contains("--duckdb"), "{message}"),
        other => panic!("gave {other:?}"),
    }
}

#[test]
fn the_runner_keeps_only_the_latest_query_of_a_slot() {
    let fixture = fixture();
    let mut runner = Runner::new(cli(&fixture));
    runner.submit(
        Slot::Query,
        "SELECT count(*) FROM range(100000000000) a".into(),
        usize::MAX,
    );
    runner.submit(Slot::Query, "SELECT 42 AS answer".into(), usize::MAX);
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut completions = Vec::new();
    while runner.any_running() && Instant::now() < deadline {
        completions.extend(runner.poll());
        thread::sleep(Duration::from_millis(10));
    }
    completions.extend(runner.poll());
    assert_eq!(completions.len(), 1);
    let output = completions.pop().unwrap().result.unwrap();
    let set = output.last().unwrap();
    assert_eq!(
        set.cell(&set.rows[0], "answer").unwrap().as_unsigned(),
        Some(42)
    );
}

#[test]
fn output_the_parser_cannot_read_is_an_output_error() {
    let fixture = fixture();
    // A line that is not JSON, then more output than a pipe holds: the CLI is
    // still writing when the reader stops and kills it.
    let statement = format!(".print \"not json{}\"", "\\nmore output".repeat(10_000));
    match cli(&fixture).run(&statement, usize::MAX) {
        Err(QueryError::Output(message)) => assert!(
            message.starts_with("unexpected output from the duckdb CLI: not json"),
            "message: {message}"
        ),
        other => panic!("expected an output error, got {other:?}"),
    }
}

/// A stand-in for the duckdb CLI: a shell script in the fixture's folder that
/// ignores its arguments and prints what a test needs the real one to.
#[cfg(unix)]
fn stand_in_cli(fixture: &support::Fixture, script: &str) -> DuckdbCli {
    use std::os::unix::fs::PermissionsExt;

    let executable = fixture.folder().join("stand-in-duckdb");
    std::fs::write(&executable, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
    DuckdbCli::new(executable, fixture.path())
}

/// A CLI that dies partway through a row, as an out-of-memory kill or a crash
/// leaves it: its message on stderr, written first, then a row cut short.
#[cfg(unix)]
#[test]
fn a_message_the_cli_prints_wins_over_a_row_cut_short() {
    let fixture = fixture();
    let cli = stand_in_cli(
        &fixture,
        "echo 'Out of Memory Error: could not allocate block' >&2\nprintf '[{\"i\":28'\nexit 1",
    );
    assert_eq!(
        cli.run("SELECT 1", usize::MAX),
        Err(QueryError::Database(
            "Out of Memory Error: could not allocate block".to_string()
        ))
    );
}

/// Output that cannot be read, here a byte that is not UTF-8, fails the query
/// rather than ending it early as if the rows before it were all there were.
#[cfg(unix)]
#[test]
fn output_that_cannot_be_read_is_an_output_error() {
    let fixture = fixture();
    let cli = stand_in_cli(&fixture, "printf '[{\"a\":1},\\n{\"a\":\"\\377\"}]\\n'");
    match cli.run("SELECT 1", usize::MAX) {
        Err(QueryError::Output(message)) => assert!(
            message.starts_with("cannot read the duckdb CLI's output"),
            "message: {message}"
        ),
        other => panic!("expected an output error, got {other:?}"),
    }
}

/// A message on stderr holding a byte that is not UTF-8 still reaches the
/// user, the byte replaced, rather than being lost whole.
#[cfg(unix)]
#[test]
fn a_message_that_is_not_utf8_still_reads() {
    let fixture = fixture();
    let cli = stand_in_cli(&fixture, "printf 'Error: a \\377 byte' >&2\nexit 1");
    assert_eq!(
        cli.run("SELECT 1", usize::MAX),
        Err(QueryError::Database("Error: a \u{FFFD} byte".to_string()))
    );
}

#[test]
fn a_double_that_is_not_finite_does_not_fail_its_result() {
    let fixture = fixture();
    let output = cli(&fixture)
        .run(
            "SELECT 'nan'::DOUBLE AS a, '-inf'::DOUBLE AS b, 'inf'::FLOAT AS c, 'NaN' AS t",
            usize::MAX,
        )
        .unwrap();
    assert_eq!(
        output.result_sets[0].rows[0],
        [
            Cell::Number("NaN".into()),
            Cell::Number("-Infinity".into()),
            Cell::Number("Infinity".into()),
            Cell::Text("NaN".into()),
        ]
    );
    // Inside a list it reads as a string; a repeated column keeps its place.
    let output = cli(&fixture)
        .run(
            "SELECT ['nan'::DOUBLE, 1.5] AS l, 'inf'::DOUBLE AS a, -('inf'::DOUBLE) AS a",
            usize::MAX,
        )
        .unwrap();
    assert_eq!(
        output.result_sets[0].rows[0],
        [
            Cell::Nested(serde_json::json!(["NaN", 1.5])),
            Cell::Number("Infinity".into()),
            Cell::Number("-Infinity".into()),
        ]
    );
}

#[test]
fn a_json_column_holding_a_value_that_is_not_finite_does_not_fail_its_result() {
    let fixture = fixture();
    let output = cli(&fixture)
        .run(
            "SELECT '[inf, -NaN, 1]'::JSON AS j, '-nan'::JSON AS k",
            usize::MAX,
        )
        .unwrap();
    assert_eq!(
        output.result_sets[0].rows[0],
        [
            Cell::Nested(serde_json::json!(["inf", "-NaN", 1])),
            Cell::Number("-nan".into()),
        ]
    );
}

#[test]
fn a_json_column_with_a_trailing_comma_does_not_fail_its_result() {
    let fixture = fixture();
    let output = cli(&fixture)
        .run(
            r#"SELECT '[1, ]'::JSON AS j, '{"a":1,}'::JSON AS k, '["x,]",]'::JSON AS s"#,
            usize::MAX,
        )
        .unwrap();
    assert_eq!(
        output.result_sets[0].rows[0],
        [
            Cell::Nested(serde_json::json!([1])),
            Cell::Nested(serde_json::json!({"a": 1})),
            Cell::Nested(serde_json::json!(["x,]"])),
        ]
    );
}

#[test]
fn a_row_longer_than_ddb_rs_reads_fails_its_result() {
    let fixture = fixture();
    let result = cli(&fixture).run("SELECT repeat('a', 17 * 1024 * 1024) AS t", usize::MAX);
    match result {
        Err(QueryError::Output(message)) => {
            assert!(message.contains("16 MiB"), "message: {message}")
        }
        other => panic!(
            "expected an output error, got {:?}",
            other.map(|output| output.result_sets.len())
        ),
    }
}

#[test]
fn a_long_error_message_is_cut() {
    let fixture = fixture();
    match cli(&fixture).run("SELECT error(repeat('b', 2000000))", usize::MAX) {
        Err(QueryError::Database(message)) => {
            assert!(message.contains("bbbb"), "message: {message:.80}");
            assert!(message.len() <= 64 * 1024 + 4, "{} bytes", message.len());
            assert!(message.ends_with('…'));
        }
        other => panic!("expected a database error, got {other:?}"),
    }
}

#[test]
fn a_json_column_holding_newlines_does_not_fail_its_result() {
    let fixture = fixture();
    let output = cli(&fixture)
        .run(
            "SELECT ('{' || chr(10) || '  \"a\": [1,' || chr(10) || '    2]}')::JSON AS j, 7 AS n \
             UNION ALL SELECT '{}'::JSON, 8",
            usize::MAX,
        )
        .unwrap();
    assert_eq!(
        output.result_sets[0].rows,
        [
            vec![
                Cell::Nested(serde_json::json!({"a": [1, 2]})),
                Cell::Number("7".into())
            ],
            vec![
                Cell::Nested(serde_json::json!({})),
                Cell::Number("8".into())
            ],
        ]
    );
}

#[test]
fn a_row_of_exactly_the_longest_length_reads_and_one_byte_more_does_not() {
    let fixture = fixture();
    // `{"t":"…"}`: the row's own text, without the `[` and `]` around it.
    let longest = ddb_rs::query_output::MAX_ROW_BYTES - "{\"t\":\"\"}".len();
    let statement = |length: usize| format!("SELECT repeat('a', {length}) AS t");
    let output = cli(&fixture).run(&statement(longest), usize::MAX);
    assert!(
        output.is_ok(),
        "{:?}",
        output.map(|output| output.result_sets.len())
    );
    let refused = cli(&fixture).run(&statement(longest + 1), usize::MAX);
    assert!(
        matches!(&refused, Err(QueryError::Output(message)) if message.contains("16 MiB")),
        "{:?}",
        refused.map(|output| output.result_sets.len())
    );
}
