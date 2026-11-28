//! SQLite model implementation.

use sqlx::{QueryBuilder, Sqlite};

pub mod application_dldata;
pub mod application_uldata;
pub mod conn;
pub mod coremgr_opdata;
pub mod network_dldata;
pub mod network_uldata;

/// SQL statement builder that binds values as parameters.
struct Sql {
    builder: QueryBuilder<Sqlite>,
    has_set: bool,
    has_where: bool,
    has_order: bool,
}

impl Sql {
    /// To create a statement with the initial SQL.
    fn new(init: String) -> Self {
        Sql {
            builder: QueryBuilder::new(init),
            has_set: false,
            has_where: false,
            has_order: false,
        }
    }

    /// To create a `SELECT` statement.
    fn select(table: &str, fields: &[&str]) -> Self {
        Sql::new(format!("SELECT {} FROM {}", fields.join(","), table))
    }

    /// To create a `SELECT COUNT(*)` statement.
    fn count(table: &str) -> Self {
        Sql::new(format!("SELECT COUNT(*) FROM {}", table))
    }

    /// To create an `INSERT` statement. Use `push_values()` of the builder to add values.
    fn insert(table: &str, fields: &[&str]) -> Self {
        Sql::new(format!("INSERT INTO {} ({}) ", table, fields.join(",")))
    }

    /// To create an `UPDATE` statement.
    fn update(table: &str) -> Self {
        Sql::new(format!("UPDATE {}", table))
    }

    /// To create a `DELETE` statement.
    fn delete(table: &str) -> Self {
        Sql::new(format!("DELETE FROM {}", table))
    }

    /// To push `SET` or `,` with the field. The caller binds the value.
    fn set(&mut self, field: &str) -> &mut QueryBuilder<Sqlite> {
        self.builder.push(match self.has_set {
            false => " SET ",
            true => ",",
        });
        self.has_set = true;
        self.builder.push(field).push("=")
    }

    /// To push `WHERE` or `AND`. The caller pushes the condition.
    fn and_where(&mut self) -> &mut QueryBuilder<Sqlite> {
        self.builder.push(match self.has_where {
            false => " WHERE ",
            true => " AND ",
        });
        self.has_where = true;
        &mut self.builder
    }

    /// To push `ORDER BY` or `,` with the field.
    fn order_by(&mut self, field: &str, asc: bool) {
        self.builder.push(match self.has_order {
            false => " ORDER BY ",
            true => ",",
        });
        self.has_order = true;
        self.builder.push(field).push(match asc {
            false => " DESC",
            true => " ASC",
        });
    }

    /// To push `LIMIT` and `OFFSET`. `None` or zero limit means no limit.
    fn limit_offset(&mut self, limit: Option<u64>, offset: u64) {
        match limit {
            Some(value) if value > 0 => self
                .builder
                .push(format!(" LIMIT {} OFFSET {}", value, offset)),
            _ => self.builder.push(format!(" LIMIT -1 OFFSET {}", offset)),
        };
    }
}
