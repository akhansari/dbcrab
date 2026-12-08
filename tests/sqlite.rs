use std::{
    error::Error,
    fs, io,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};

type TestResult = Result<(), Box<dyn Error>>;

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Result<Self, Box<dyn Error>> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let path = std::env::temp_dir().join(format!(
            "dbcrab-sqlite-{}-{timestamp}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }

    fn cli(&self) -> Command {
        let mut command = cli();
        command.current_dir(&self.0);
        command
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn cli() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_dbcrab"));
    command.args(["--format", "column-json"]);
    command
}

fn response(command: &mut Command) -> Result<(Output, Value), Box<dyn Error>> {
    let output = command.output()?;
    let body = serde_json::from_slice(&output.stdout).map_err(|error| {
        io::Error::other(format!(
            "{error}; stdout: {}; stderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        ))
    })?;
    Ok((output, body))
}

fn succeeded(command: &mut Command) -> Result<Value, Box<dyn Error>> {
    let (output, body) = response(command)?;
    assert!(output.status.success(), "{body}");
    Ok(body)
}

fn fixture_table(dir: &TestDirectory) -> TestResult {
    succeeded(dir.cli().args([
        "sqlite://app%20data.db?mode=rwc",
        "--allow-write",
        "-e",
        "create table items(id integer primary key, label text unique)",
    ]))?;
    Ok(())
}

#[test]
fn sqlite_help_lists_supported_commands_and_source_targets() -> TestResult {
    let result = succeeded(cli().args([":memory:", "-:", "help"]))?;

    let rows = result["sections"][0]["result"]["rows"]
        .as_array()
        .ok_or("missing help rows")?;
    assert!(!rows.iter().any(|row| row[0] == "roles"));
    let source = rows
        .iter()
        .find(|row| row[0] == "source")
        .ok_or("missing source")?;
    assert_eq!(source[1], "source <table-or-view> [-v] [-x]");
    Ok(())
}

#[test]
fn in_memory_queries_preserve_sqlite_storage_classes() -> TestResult {
    let sql = "select 1 as value union all select '002' union all select 2.5 \
               union all select x'ff' union all select null;";

    let result = succeeded(cli().args(["sqlite::memory:", "-e", sql]))?;

    assert_eq!(result["columns"], json!([["value", "MIXED"]]));
    assert_eq!(
        result["rows"],
        json!([[1], ["002"], [2.5], ["\\xff"], [null]])
    );
    Ok(())
}

#[test]
fn describes_a_table_opened_by_bare_file_path() -> TestResult {
    let dir = TestDirectory::new()?;
    fixture_table(&dir)?;

    let result = succeeded(dir.cli().args(["app data.db", "-:", "describe main.items"]))?;

    assert_eq!(
        result["sections"][0]["result"]["rows"],
        json!([["main", "items", "table"]])
    );
    assert_eq!(result["sections"][1]["result"]["rows"][0][0], "id");
    assert_eq!(result["sections"][1]["result"]["rows"][1][0], "label");
    assert_eq!(result["sections"][2]["title"], "Indexes");
    Ok(())
}

#[test]
fn lists_views_matching_the_filter() -> TestResult {
    let dir = TestDirectory::new()?;
    fixture_table(&dir)?;
    succeeded(dir.cli().args([
        "app data.db",
        "--allow-write",
        "-e",
        "create view item_labels as select label from items",
    ]))?;

    let result = succeeded(dir.cli().args(["app data.db", "-:", "views labels"]))?;

    assert_eq!(
        result["sections"][0]["result"]["rows"],
        json!([["main", "item_labels", "view", 1, 0, 0]])
    );
    Ok(())
}

#[test]
fn reports_view_definition_from_sqlite_schema() -> TestResult {
    let dir = TestDirectory::new()?;
    fixture_table(&dir)?;
    let sql = "create view item_labels as select label from items";
    succeeded(dir.cli().args(["app data.db", "--allow-write", "-e", sql]))?;

    let result = succeeded(
        dir.cli()
            .args(["app data.db", "-:", "source main.item_labels -v"]),
    )?;

    assert_eq!(
        result["sections"][0]["result"]["rows"],
        json!([[sql.replacen("create view", "CREATE VIEW", 1)]])
    );
    Ok(())
}

#[test]
fn read_only_mode_rejects_changes_to_sqlite_settings() -> TestResult {
    let (output, result) = response(cli().args([":memory:", "-e", "pragma query_only = 0"]))?;

    assert!(!output.status.success());
    assert!(
        result["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("--allow-write")),
        "{result}"
    );
    Ok(())
}

#[test]
fn rejects_multiple_sqlite_statements_in_one_execute_call() -> TestResult {
    let (output, result) = response(cli().args([":memory:", "-e", "select [a;b]; select 2"]))?;

    assert!(!output.status.success());
    assert!(
        result["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("exactly one SQL statement")),
        "{result}"
    );
    Ok(())
}

#[test]
fn executes_multi_step_trigger_definitions_as_one_statement() -> TestResult {
    let dir = TestDirectory::new()?;
    fixture_table(&dir)?;
    let trigger = "create trigger label_default after insert on items begin \
                   update items set label = 'a;b' where id = new.id; \
                   update items set label = label || '!' where id = new.id; end;";
    succeeded(
        dir.cli()
            .args(["app data.db", "--allow-write", "-e", trigger]),
    )?;

    let changed = succeeded(dir.cli().args([
        "app data.db",
        "--allow-write",
        "-e",
        "insert into items default values",
    ]))?;

    assert_eq!(changed["rows_affected"], 1);
    let result = succeeded(
        dir.cli()
            .args(["app data.db", "-e", "select label from items"]),
    )?;
    assert_eq!(result["rows"], json!([["a;b!"]]));
    Ok(())
}

#[test]
fn reports_rows_for_sqlite_pragma() -> TestResult {
    let dir = TestDirectory::new()?;
    fixture_table(&dir)?;

    let result = succeeded(
        dir.cli()
            .args(["app data.db", "-e", "pragma main.table_info(items)"]),
    )?;

    assert_eq!(result["kind"], "rows");
    assert_eq!(result["rows"][0][1], "id");
    Ok(())
}

#[test]
fn rejects_writes_in_read_only_mode() -> TestResult {
    let dir = TestDirectory::new()?;
    fixture_table(&dir)?;

    let (output, result) = response(dir.cli().args([
        "app data.db",
        "-e",
        "with next_id as (select 1) insert into items(id) select * from next_id",
    ]))?;

    assert!(!output.status.success());
    assert!(
        result["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("--allow-write")),
        "{result}"
    );
    let result = succeeded(
        dir.cli()
            .args(["app data.db", "-e", "select count(*) from items"]),
    )?;
    assert_eq!(result["rows"], json!([[0]]));
    Ok(())
}

#[test]
fn read_only_mode_does_not_create_missing_files() -> TestResult {
    let dir = TestDirectory::new()?;

    let output = dir
        .cli()
        .args(["sqlite://missing.db?mode=rwc", "-e", "select 1"])
        .output()?;

    assert!(!output.status.success());
    assert!(!dir.0.join("missing.db").exists());
    Ok(())
}

#[test]
fn interrupts_sqlite_statements_at_the_configured_timeout() -> TestResult {
    let sql = "with recursive numbers(n) as (values (1) union all select n + 1 \
               from numbers where n < 10000000) select sum(n) from numbers";

    let (output, result) =
        response(cli().args([":memory:", "--statement-timeout", "1ms", "-e", sql]))?;

    assert!(!output.status.success());
    assert!(
        result["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("timed out")),
        "{result}"
    );
    Ok(())
}

#[test]
fn named_sql_rolls_back_earlier_sqlite_writes_when_a_statement_fails() -> TestResult {
    let dir = TestDirectory::new()?;
    fixture_table(&dir)?;
    fs::create_dir(dir.0.join("named"))?;
    fs::write(
        dir.0.join("config.kdl"),
        "named-sql { shared-path \"named\"; }\n",
    )?;
    fs::write(
        dir.0.join("named/add.sql"),
        "insert into items(label) values (:label);\ninsert into items(label) values (:label);",
    )?;

    let output = dir
        .cli()
        .args([
            "--config",
            "config.kdl",
            "app data.db",
            "--allow-write",
            "-:",
            "run add label=first",
        ])
        .output()?;

    assert!(!output.status.success(), "{output:?}");
    let result = String::from_utf8(output.stdout)?;
    assert!(result.contains("\"rows_affected\":1"), "{result}");
    assert!(result.contains("\"status\":\"rolled_back\""), "{result}");
    let final_rows = succeeded(
        dir.cli()
            .args(["app data.db", "-e", "select label from items"]),
    )?;
    assert_eq!(final_rows["row_count"], 0);
    Ok(())
}
