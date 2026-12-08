use std::time::{Duration, Instant};

use futures_util::TryStreamExt;
use sqlx::{AssertSqlSafe, Either, SqliteConnection};

use crate::{
    errors::{AppError, AppResult},
    render::ResultGrid,
    sql::{is_read_only_sqlite, sqlite_has_returning, sqlite_statement_keyword},
};

pub enum StatementResult {
    Rows(ResultGrid),
    RowsAffected(u64),
}

pub fn require_read_only(statement: &str) -> AppResult<()> {
    if is_read_only_sqlite(statement) {
        Ok(())
    } else {
        Err(AppError::message(
            "read-only SQLite agent mode only allows SELECT, VALUES, read-only WITH, their EXPLAIN forms, and supported read-only pragmas; pass --allow-write to run other statements",
        ))
    }
}

pub fn parse_timeout(input: &str) -> AppResult<Option<Duration>> {
    let input = input.trim();
    let (number, unit) = input.split_at(
        input
            .find(|ch: char| !ch.is_ascii_digit() && ch != '.')
            .unwrap_or(input.len()),
    );
    let seconds_per_unit = match unit.trim() {
        "us" => Some(0.000_001),
        "" | "ms" => Some(0.001),
        "s" => Some(1.0),
        "min" => Some(60.0),
        "h" => Some(3_600.0),
        "d" => Some(86_400.0),
        _ => None,
    };
    number
        .parse::<f64>()
        .ok()
        .zip(seconds_per_unit)
        .and_then(|(number, unit)| Duration::try_from_secs_f64(number * unit).ok())
        .map(|duration| (!duration.is_zero()).then_some(duration))
        .ok_or_else(|| AppError::message("invalid SQLite statement timeout; use a duration such as 250ms or 10s, or 0 to disable"))
}

pub async fn execute(
    connection: &mut SqliteConnection,
    statement: &str,
    values: &[Option<String>],
    timeout: Option<Duration>,
) -> AppResult<StatementResult> {
    if statement.contains('\0') {
        return Err(AppError::message("SQLite SQL cannot contain NUL bytes"));
    }
    if let Some(timeout) = timeout {
        let started = Instant::now();
        connection
            .lock_handle()
            .await?
            .set_progress_handler(1_000, move || started.elapsed() < timeout);
    }

    let result = execute_query(connection, statement, values)
        .await
        .map_err(|error| {
            if timeout.is_some()
                && error
                    .as_database_error()
                    .and_then(|error| error.code())
                    .is_some_and(|code| code == "9")
            // SQLITE_INTERRUPT
            {
                AppError::sqlite_timeout(error)
            } else {
                error.into()
            }
        });
    if timeout.is_some() {
        let cleanup = connection
            .lock_handle()
            .await
            .map(|mut handle| handle.remove_progress_handler());
        if result.is_ok() {
            cleanup?;
        }
    }
    result
}

async fn execute_query(
    connection: &mut SqliteConnection,
    statement: &str,
    values: &[Option<String>],
) -> Result<StatementResult, sqlx::Error> {
    // SQLite may return rows from PRAGMA or DML with RETURNING. Consume the
    // result in one pass rather than preparing the statement twice.
    let mut rows = Vec::new();
    let mut rows_affected = 0;
    let mut results = if values.is_empty() {
        sqlx::raw_sql(AssertSqlSafe(statement)).fetch_many(connection)
    } else {
        let query = values
            .iter()
            .fold(sqlx::query(AssertSqlSafe(statement)), |query, value| {
                query.bind(value.as_deref())
            });
        #[allow(deprecated)]
        query.fetch_many(connection)
    };
    while let Some(result) = results.try_next().await? {
        match result {
            Either::Left(result) => rows_affected = result.rows_affected(),
            Either::Right(row) => rows.push(row),
        }
    }

    let keyword = sqlite_statement_keyword(statement);
    Ok(
        if !rows.is_empty()
            || matches!(
                keyword.as_deref(),
                Some("select" | "values" | "with" | "explain" | "pragma")
            )
            || sqlite_has_returning(statement)
        {
            StatementResult::Rows(ResultGrid::from_sqlite_rows(&rows)?)
        } else if matches!(
            keyword.as_deref(),
            Some("delete" | "insert" | "replace" | "update")
        ) {
            StatementResult::RowsAffected(rows_affected)
        } else {
            // SQLite reports the previous DML count for DDL and similar statements.
            StatementResult::RowsAffected(0)
        },
    )
}
