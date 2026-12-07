//! The explorer end to end: keys in, a screen out, rendered into an
//! offscreen terminal over a real database.

mod support;

use std::thread;
use std::time::{Duration, Instant};

use ddb_rs::application::{Application, Focus, Loadable, Popup, Settings, Tab};
use ddb_rs::catalog::{STARTUP_STATEMENT, Startup};
use ddb_rs::duckdb_cli::DuckdbCli;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use support::{Fixture, duckdb_executable, fixture};

fn open(fixture: &Fixture, page_size: usize) -> Application {
    let cli = DuckdbCli::new(duckdb_executable(), fixture.path());
    let startup = Startup::from_output(&cli.run(STARTUP_STATEMENT, usize::MAX).unwrap()).unwrap();
    let mut application = Application::new(
        cli,
        startup,
        Settings {
            row_limit: 100,
            page_size,
        },
    );
    settle(&mut application);
    application
}

/// Ticks until every query has answered and the selection has loaded.
fn settle(application: &mut Application) {
    let deadline = Instant::now() + Duration::from_secs(20);
    thread::sleep(Duration::from_millis(150));
    loop {
        application.tick();
        if !application.any_running() || Instant::now() > deadline {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    application.tick();
}

fn press(application: &mut Application, code: KeyCode) {
    application.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn type_text(application: &mut Application, text: &str) {
    for character in text.chars() {
        press(application, KeyCode::Char(character));
    }
}

fn screen(application: &mut Application) -> String {
    let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
    terminal
        .draw(|frame| ddb_rs::ui::render(frame, application))
        .unwrap();
    let buffer = terminal.backend().buffer();
    (0..buffer.area.height)
        .map(|row| {
            (0..buffer.area.width)
                .map(|column| buffer[(column, row)].symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn it_opens_on_the_first_relation_with_its_rows() {
    let fixture = fixture();
    let mut application = open(&fixture, 200);
    let current = application.current_relation().unwrap().name.display();
    assert_eq!(current, "archive.odd \"name\"");
    let screen = screen(&mut application);
    assert!(screen.contains("READ-ONLY"), "{screen}");
    assert!(screen.contains("explore.duckdb"), "{screen}");
    assert!(screen.contains("products"), "{screen}");
    assert!(screen.contains("two↵lines"), "{screen}");
}

#[test]
fn moving_in_the_sidebar_loads_the_relation_once_it_rests() {
    let fixture = fixture();
    let mut application = open(&fixture, 200);
    press(&mut application, KeyCode::Char('j'));
    settle(&mut application);
    assert_eq!(
        application.current_relation().unwrap().name.display(),
        "main.products"
    );
    assert_eq!(application.count, Loadable::Ready(450));
    let screen = screen(&mut application);
    assert!(screen.contains("450 rows"), "{screen}");
    assert!(screen.contains("product 1"), "{screen}");
    assert!(screen.contains("◆"), "the primary key is marked: {screen}");
}

#[test]
fn the_filter_narrows_the_sidebar() {
    let fixture = fixture();
    let mut application = open(&fixture, 200);
    press(&mut application, KeyCode::Char('/'));
    type_text(&mut application, "plen");
    press(&mut application, KeyCode::Enter);
    settle(&mut application);
    assert_eq!(application.visible.len(), 1);
    assert_eq!(
        application.current_relation().unwrap().name.display(),
        "main.plentiful"
    );
    press(&mut application, KeyCode::Esc);
    assert_eq!(application.visible.len(), 3);
}

#[test]
fn the_data_view_reads_further_pages_as_the_cursor_nears_the_end() {
    let fixture = fixture();
    let mut application = open(&fixture, 100);
    press(&mut application, KeyCode::Char('j'));
    settle(&mut application);
    press(&mut application, KeyCode::Enter);
    assert_eq!(application.focus, Focus::Main);
    assert_eq!(application.data.grid.as_ref().unwrap().rows.len(), 100);
    for _ in 0..4 {
        press(&mut application, KeyCode::Char('G'));
        settle(&mut application);
    }
    assert_eq!(application.data.grid.as_ref().unwrap().rows.len(), 450);
    assert!(application.data.exhausted);
}

#[test]
fn sorting_cycles_up_down_and_off() {
    let fixture = fixture();
    let mut application = open(&fixture, 200);
    press(&mut application, KeyCode::Char('j'));
    settle(&mut application);
    press(&mut application, KeyCode::Enter);
    press(&mut application, KeyCode::Char('l'));
    press(&mut application, KeyCode::Char('l'));
    press(&mut application, KeyCode::Char('s'));
    settle(&mut application);
    assert_eq!(application.data.sort.as_ref().unwrap().column, "stock");
    assert!(screen(&mut application).contains("stock ↑"));
    press(&mut application, KeyCode::Char('s'));
    settle(&mut application);
    assert!(screen(&mut application).contains("stock ↓"));
    let grid = application.data.grid.as_ref().unwrap();
    // Stocks run from 2001 to 2450 (`2000 + range % 700` over 1–450).
    assert_eq!(grid.rows[0][2].as_unsigned(), Some(2450));
    press(&mut application, KeyCode::Char('s'));
    settle(&mut application);
    assert!(application.data.sort.is_none());
}

#[test]
fn the_schema_tab_shows_columns_constraints_indexes_and_the_definition() {
    let fixture = fixture();
    let mut application = open(&fixture, 200);
    press(&mut application, KeyCode::Char('j'));
    settle(&mut application);
    press(&mut application, KeyCode::Char('2'));
    assert_eq!(application.tab, Tab::Schema);
    let screen = screen(&mut application);
    for expected in [
        "stock",
        "not null",
        "'none'",
        "products_stock",
        "primary key",
        "CREATE TABLE products",
        "what the shop sells",
    ] {
        assert!(screen.contains(expected), "{expected} missing:\n{screen}");
    }
}

#[test]
fn the_summary_runs_on_request() {
    let fixture = fixture();
    let mut application = open(&fixture, 200);
    press(&mut application, KeyCode::Char('j'));
    settle(&mut application);
    press(&mut application, KeyCode::Char('3'));
    assert_eq!(application.summary, Loadable::Idle);
    assert!(screen(&mut application).contains("SUMMARIZE main.products"));
    press(&mut application, KeyCode::Tab);
    press(&mut application, KeyCode::Enter);
    settle(&mut application);
    let grid = application.summary.ready().expect("the summary ran");
    assert_eq!(grid.rows.len(), 4);
    assert!(
        grid.columns
            .iter()
            .any(|column| column.name == "approx_unique")
    );
}

#[test]
fn the_sql_view_runs_the_editor_and_refuses_writes() {
    let fixture = fixture();
    let mut application = open(&fixture, 200);
    press(&mut application, KeyCode::Char('j'));
    settle(&mut application);
    press(&mut application, KeyCode::Char('4'));
    assert_eq!(application.tab, Tab::Query);
    assert!(
        application
            .query
            .editor
            .lines()
            .join("\n")
            .contains("\"main\".\"products\"")
    );
    press(&mut application, KeyCode::F(5));
    settle(&mut application);
    assert_eq!(application.query.result.ready().unwrap().rows.len(), 100);

    application.query.editor = ratatui_textarea::TextArea::from(["DELETE FROM products"]);
    press(&mut application, KeyCode::F(5));
    settle(&mut application);
    match &application.query.result {
        Loadable::Failed(message) => assert!(message.contains("read-only"), "{message}"),
        other => panic!("gave {other:?}"),
    }
    assert!(screen(&mut application).contains("DuckDB refused this"));
}

#[test]
fn the_sql_view_stops_at_the_row_limit() {
    let fixture = fixture();
    let mut application = open(&fixture, 200);
    application.set_tab(Tab::Query);
    application.query.editor = ratatui_textarea::TextArea::from(["SELECT * FROM range(1000000)"]);
    press(&mut application, KeyCode::F(5));
    settle(&mut application);
    assert!(application.query.truncated);
    assert_eq!(application.query.result.ready().unwrap().rows.len(), 100);
    assert!(screen(&mut application).contains("stopped at 100 rows"));
}

#[test]
fn enter_opens_the_row_with_every_value_in_full() {
    let fixture = fixture();
    let mut application = open(&fixture, 200);
    press(&mut application, KeyCode::Tab);
    press(&mut application, KeyCode::Enter);
    match &application.popup {
        Some(Popup::Row { fields, .. }) => {
            assert_eq!(fields[0].value, "two\nlines");
            assert!(fields[2].value.contains("\"b\": \"z\""));
        }
        other => panic!("gave {other:?}"),
    }
    let screen = screen(&mut application);
    assert!(screen.contains("Row 1"), "{screen}");
    press(&mut application, KeyCode::Esc);
    assert!(application.popup.is_none());
}

#[test]
fn q_quits_outside_the_editor_only() {
    let fixture = fixture();
    let mut application = open(&fixture, 200);
    application.set_tab(Tab::Query);
    press(&mut application, KeyCode::Tab);
    assert_eq!(application.focus, Focus::Editor);
    press(&mut application, KeyCode::Char('q'));
    assert!(!application.should_quit);
    press(&mut application, KeyCode::Esc);
    press(&mut application, KeyCode::Char('q'));
    assert!(application.should_quit);
}
