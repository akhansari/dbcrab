# DBCrab

DBCrab is a modern REPL-first client for PostgreSQL and SQLite.

[Documentation](https://akhansari.gitlab.io/dbcrab/) | [crates.io](https://crates.io/crates/dbcrab) | [Releases](https://gitlab.com/akhansari/dbcrab/-/releases)

REPL view:

![DBCrab REPL](docs/assets/repl.png)

Full-screen TUI view:

![DBCrab TUI](docs/assets/tui.png)

## Features

- Multiline SQL editing with highlighting, persistent history, and schema-aware,
  context-aware completion.
- A separate command editor for catalog discovery, object inspection, reusable
  named SQL, and CSV transfer.
- Automatic inline or full-screen result display, including cell preview and
  guarded updates for eligible table-backed results.
- Emacs and Vi editing with configurable editor, prompt, command, and TUI keys.
- Context-isolated history and named SQL for different projects or databases.
- Agentic mode for safe, bounded SQL and command execution by LLM agents.

## Install

### Homebrew

On Linux or macOS with [Homebrew](https://brew.sh/):

```sh
brew tap akhansari/tap https://gitlab.com/akhansari/homebrew-tap.git
brew install akhansari/tap/dbcrab
```

### Cargo

```sh
cargo install --locked dbcrab
```

### Prebuilt release

Install a prebuilt release for Linux, Windows, or macOS:

```sh
curl -fsSL https://gitlab.com/akhansari/dbcrab/-/raw/main/install.sh | sh
```

## Start

Pass a PostgreSQL URL, a SQLite file path, or a SQLite URL:

```sh
dbcrab postgres://user@localhost/database
dbcrab ./app.db
dbcrab 'sqlite://app.db?mode=rwc'  # open or create a database
dbcrab ':memory:'                  # temporary in-memory database
```

Type SQL at the `>` prompt and end each statement with a semicolon.\
Press `:` on an empty prompt to enter DBCrab command mode.

SQLite supports SQL execution, schema completion and inspection, named SQL,
and the result viewer. CSV transfer commands and in-grid editing are
PostgreSQL-only.

Read the [Quickstart](https://akhansari.gitlab.io/dbcrab/quickstart/)
or browse the [full documentation](https://akhansari.gitlab.io/dbcrab/).
