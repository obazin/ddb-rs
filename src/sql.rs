//! The SQL ddb-rs writes: quoting, and the statements behind each view.
//!
//! Every name comes from the database's own catalog, and is still quoted, so a
//! table called `select` or `a"b` reads like any other.

use crate::catalog::RelationName;

/// `name` as a DuckDB identifier: double-quoted, inner quotes doubled.
pub fn quote_identifier(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// `text` as a SQL string literal: single-quoted, inner quotes doubled.
pub fn quote_literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// `"schema"."name"`.
pub fn qualified_name(relation: &RelationName) -> String {
    format!(
        "{}.{}",
        quote_identifier(&relation.schema),
        quote_identifier(&relation.name)
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
    Ascending,
    Descending,
}

/// The order of the Data view: one column, one direction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sort {
    pub column: String,
    pub direction: SortDirection,
}

/// One page of a relation's rows, in the order `sort` gives, if any.
pub fn page_statement(
    relation: &RelationName,
    sort: Option<&Sort>,
    limit: usize,
    offset: usize,
) -> String {
    let order = match sort {
        Some(sort) => {
            let direction = match sort.direction {
                SortDirection::Ascending => "ASC",
                SortDirection::Descending => "DESC",
            };
            format!(
                " ORDER BY {} {direction} NULLS LAST",
                quote_identifier(&sort.column)
            )
        }
        None => String::new(),
    };
    format!(
        "SELECT * FROM {}{order} LIMIT {limit} OFFSET {offset}",
        qualified_name(relation)
    )
}

/// The exact number of rows of a relation.
pub fn count_statement(relation: &RelationName) -> String {
    format!(
        "SELECT count(*) AS row_count FROM {}",
        qualified_name(relation)
    )
}

/// DuckDB's per-column statistics of a relation: it reads every row.
pub fn summarize_statement(relation: &RelationName) -> String {
    format!("SUMMARIZE {}", qualified_name(relation))
}

/// The starting query of the SQL view, for a relation.
pub fn sample_statement(relation: &RelationName) -> String {
    format!("SELECT *\nFROM {}\nLIMIT 100;", qualified_name(relation))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relation(schema: &str, name: &str) -> RelationName {
        RelationName {
            schema: schema.into(),
            name: name.into(),
        }
    }

    #[test]
    fn identifiers_and_literals_double_their_quotes() {
        assert_eq!(quote_identifier("a\"b"), "\"a\"\"b\"");
        assert_eq!(quote_literal("it's"), "'it''s'");
        assert_eq!(
            qualified_name(&relation("main", "select")),
            "\"main\".\"select\""
        );
    }

    #[test]
    fn a_page_without_sort_is_limit_and_offset() {
        assert_eq!(
            page_statement(&relation("main", "orders"), None, 200, 400),
            "SELECT * FROM \"main\".\"orders\" LIMIT 200 OFFSET 400"
        );
    }

    #[test]
    fn a_sorted_page_orders_by_the_quoted_column_with_nulls_last() {
        let sort = Sort {
            column: "unit price".into(),
            direction: SortDirection::Descending,
        };
        assert_eq!(
            page_statement(&relation("main", "orders"), Some(&sort), 200, 0),
            "SELECT * FROM \"main\".\"orders\" ORDER BY \"unit price\" DESC NULLS LAST LIMIT 200 OFFSET 0"
        );
    }
}
