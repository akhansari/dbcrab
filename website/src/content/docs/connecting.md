---
title: Connecting
description: Open a PostgreSQL or SQLite database and understand DBCrab's startup metadata loading.
---

DBCrab takes one database URL or SQLite file path as its positional argument:

```text
dbcrab [OPTIONS] <CONNECTION>
```

For PostgreSQL, the complete feature set requires version 12 or newer. SQLite
is bundled; no separate SQLite installation is needed.

## SQLite

```sh
dbcrab ./app.db                       # open an existing file
dbcrab 'sqlite://app.db?mode=rwc'       # open or create the file
dbcrab 'sqlite:///abs/path/app.db?mode=ro'
dbcrab ':memory:'                      # lasts until you exit
```

SQLite supports the REPL and result viewer, non-interactive SQL, and named SQL
with `:parameter` bindings. In command mode, use `tables`, `views`, `schemas`,
`databases`, `functions`, `describe`, `source`, and `refresh`. For attached
databases, qualify names as `schema.table`.

Non-interactive modes open SQLite files read-only unless you pass
`--allow-write`. Read-only SQL execution accepts `SELECT`, `VALUES`, and
read-only `WITH` queries, plus their `EXPLAIN` forms and common introspection
pragmas such as `PRAGMA table_info('users');`.
SQLite's statement timeout interrupts long-running SQL execution; time spent
waiting for a database lock is governed separately by SQLite's busy timeout.

CSV transfer commands, in-grid editing, and PostgreSQL-specific metadata
such as roles and privileges are not available on SQLite.

## PostgreSQL connection examples

```sh
# Local server with the default PostgreSQL port
dbcrab 'postgres://app@localhost/app'

# Explicit port and password
dbcrab 'postgres://app:secret@db.example.com:5432/app'

# Require TLS
dbcrab 'postgres://app@db.example.com/app?sslmode=require'
```

Percent-encode reserved characters in URI usernames, passwords, database names,
and query parameters.

:::caution
A password embedded directly in a command can be retained by shell history and
visible to other local processes. Prefer a protected environment variable,
password manager, or DBCrab's interactive password prompt.
:::

```sh
export DATABASE_URL='postgres://app@db.example.com/app?sslmode=require'
dbcrab "$DATABASE_URL"
```

## Password retry

If PostgreSQL rejects authentication with SQLSTATE `28P01`, interactive DBCrab
prompts for a password and retries. Input is hidden. Press **Enter** to submit,
**Backspace** to edit, or **Ctrl-C**/**Ctrl-D** to cancel.

The same retry path is used before noninteractive `--execute` and `--command`
runs. Because the prompt reads terminal input, supply usable credentials before
starting DBCrab from a job without a terminal.

## Startup metadata

After connecting, DBCrab loads schemas, relations, and columns for completion and
object inspection. It excludes PostgreSQL catalog, information-schema, toast,
and temporary schemas from normal completion metadata.

When an interactive database has more than 1,000 relations, DBCrab asks before
loading all columns. Skipping them keeps startup bounded but limits broad column
completion. Run `refresh` from command mode after schema changes or when you want
to reload metadata.

DBCrab uses one pooled connection and a 10-second pool acquire timeout.

## Inspect the active connection

Press `:` at an empty SQL prompt, then run:

```text
: connection
```

For SQLite, the result shows the engine version and database path. For
PostgreSQL, it includes the database, user, host and port, server version,
backend PID, SSL state, current schema, and search path without echoing the
password.
Use `session` for DBCrab context, history, and configuration paths.

## Diagnose a failure

DBCrab reports PostgreSQL severity, SQLSTATE, message, detail, and hint when the
server supplies them. It adds friendlier guidance for invalid passwords and
missing databases.

See [Troubleshooting](../troubleshooting/) for common connection and completion
problems, or continue to the [Quickstart](../quickstart/).
