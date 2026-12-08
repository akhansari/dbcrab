use std::time::Instant;

use sqlx::SqlitePool;

use super::{
    NamedExecutionCompletion, NamedExecutionError, NamedStatementOutput, NamedStatementResult,
    ParameterOccurrence, PreparedNamedSql, validate_parameter_name,
};
use crate::{
    connection::sqlite::{self, StatementResult},
    errors::AppError,
    sql::sqlite_parameters,
};

pub(super) fn scan_parameters(input: &str) -> (Vec<ParameterOccurrence>, Vec<String>) {
    let mut parameters = Vec::new();
    let mut diagnostics = Vec::new();
    for (start, token) in sqlite_parameters(input) {
        if let Some(token) = token {
            if let Some(name) = token.strip_prefix(':')
                && validate_parameter_name(name).is_ok()
            {
                parameters.push(ParameterOccurrence {
                    name: name.to_owned(),
                    start,
                    end: start + token.len(),
                });
            } else {
                diagnostics.push(format!(
                    "invalid SQLite parameter at byte {}; use a lowercase `:parameter`",
                    start + 1
                ));
            }
        } else {
            diagnostics.push(format!(
                "unterminated SQLite quote or comment at byte {}",
                start + 1
            ));
        }
    }
    (parameters, diagnostics)
}

pub(super) async fn execute_prepared(
    pool: &SqlitePool,
    prepared: &PreparedNamedSql,
    read_only: bool,
    statement_timeout: Option<&str>,
    mut on_output: impl FnMut(NamedStatementOutput),
) -> Result<NamedExecutionCompletion, NamedExecutionError> {
    let execution_error = |error: AppError| NamedExecutionError {
        error,
        statement: None,
        rolled_back: false,
    };
    if read_only {
        for statement in &prepared.statements {
            sqlite::require_read_only(&statement.source).map_err(|error| NamedExecutionError {
                error,
                statement: Some(statement.source.clone()),
                rolled_back: false,
            })?;
        }
    }
    let timeout = statement_timeout
        .map(sqlite::parse_timeout)
        .transpose()
        .map_err(execution_error)?
        .flatten();
    let mut tx = pool
        .begin()
        .await
        .map_err(|error| execution_error(error.into()))?;
    for statement in &prepared.statements {
        let started = Instant::now();
        let result =
            match sqlite::execute(&mut tx, &statement.sql, &statement.values, timeout).await {
                Ok(StatementResult::Rows(grid)) => NamedStatementResult::Rows(grid),
                Ok(StatementResult::RowsAffected(rows)) => NamedStatementResult::RowsAffected(rows),
                Err(error) => {
                    return Err(NamedExecutionError {
                        error,
                        statement: Some(statement.sql.clone()),
                        rolled_back: tx.rollback().await.is_ok(),
                    });
                }
            };
        on_output(NamedStatementOutput {
            statement: statement.source.clone(),
            elapsed_ms: started.elapsed().as_millis(),
            result,
        });
    }
    if read_only {
        tx.rollback()
            .await
            .map_err(|error| execution_error(error.into()))?;
        Ok(NamedExecutionCompletion::ReadOnly)
    } else {
        tx.commit()
            .await
            .map_err(|error| execution_error(error.into()))?;
        Ok(NamedExecutionCompletion::Committed)
    }
}
