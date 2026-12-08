pub mod sqlite;

use std::{
    io::{self, Write},
    time::Duration,
};

use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    terminal,
};
use sqlx::{
    PgPool, SqlitePool,
    postgres::{PgConnectOptions, PgPoolOptions},
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};

use crate::{
    errors::{AppError, AppResult},
    sql::SqlDialect,
};

pub enum DatabasePool {
    Postgres(PgPool),
    Sqlite(SqlitePool),
}

impl DatabasePool {
    pub fn dialect(&self) -> SqlDialect {
        match self {
            Self::Postgres(_) => SqlDialect::Postgres,
            Self::Sqlite(_) => SqlDialect::Sqlite,
        }
    }

    pub fn postgres(&self) -> AppResult<&PgPool> {
        match self {
            Self::Postgres(pool) => Ok(pool),
            Self::Sqlite(_) => Err(AppError::message(
                "this command is only available on PostgreSQL connections",
            )),
        }
    }
}

pub async fn connect(connection: &str, sqlite_read_only: bool) -> AppResult<DatabasePool> {
    if dialect_for(connection) == SqlDialect::Sqlite {
        let mut options = if connection.starts_with("sqlite:") || connection == ":memory:" {
            connection.parse::<SqliteConnectOptions>()?
        } else {
            SqliteConnectOptions::new().filename(connection)
        };
        if sqlite_read_only {
            options = options
                .read_only(true)
                .create_if_missing(false)
                .pragma("query_only", "ON");
        }
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            // Keep in-memory databases and connection-local state (ATTACH, TEMP) alive.
            .idle_timeout(None)
            .max_lifetime(None)
            .acquire_timeout(Duration::from_secs(10))
            .connect_with(options)
            .await?;
        Ok(DatabasePool::Sqlite(pool))
    } else {
        connect_postgres(connection)
            .await
            .map(DatabasePool::Postgres)
    }
}

pub fn dialect_for(connection: &str) -> SqlDialect {
    if connection.starts_with("postgres:")
        || connection.starts_with("postgresql:")
        || (!connection.starts_with("sqlite:") && connection.contains("://"))
    {
        SqlDialect::Postgres
    } else {
        SqlDialect::Sqlite
    }
}

async fn connect_postgres(connection: &str) -> AppResult<PgPool> {
    let options = connection.parse::<PgConnectOptions>()?;

    match connect_with(options.clone()).await {
        Ok(pool) => Ok(pool),
        Err(err) if is_password_auth_error(&err) => {
            let password = read_password()?;
            connect_with(options.password(&password))
                .await
                .map_err(Into::into)
        }
        Err(err) => Err(err.into()),
    }
}

async fn connect_with(options: PgConnectOptions) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(10))
        .connect_with(options)
        .await
}

fn is_password_auth_error(err: &sqlx::Error) -> bool {
    err.as_database_error()
        .and_then(|db| db.code())
        .is_some_and(|code| code.as_ref() == "28P01")
}

fn read_password() -> AppResult<String> {
    print!("Password: ");
    io::stdout().flush()?;
    terminal::enable_raw_mode()?;

    let result = read_password_raw();
    let disable_result = terminal::disable_raw_mode();
    println!();

    disable_result?;
    result
}

fn read_password_raw() -> AppResult<String> {
    let mut password = String::new();

    loop {
        let Event::Key(key) = event::read()? else {
            continue;
        };

        if key.kind != KeyEventKind::Press {
            continue;
        }

        match key.code {
            KeyCode::Enter => return Ok(password),
            KeyCode::Backspace => {
                password.pop();
            }
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                return Err(AppError::message("password prompt interrupted"));
            }
            KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                return Err(AppError::message("password prompt received EOF"));
            }
            KeyCode::Char(ch) => password.push(ch),
            _ => {}
        }
    }
}
