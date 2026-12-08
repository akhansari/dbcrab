use sqlx::{AssertSqlSafe, Row, SqlitePool};

use super::{
    Candidate, CommandInfo, ListKind, MetaSection, ObjectKindFilter, ObjectTarget,
    SourceKindFilter, candidates_grid, parse_object_target, section,
};
use crate::{
    errors::{AppError, AppResult},
    render::ResultGrid,
};

pub(super) fn command_info(info: CommandInfo) -> Option<CommandInfo> {
    Some(match info.name {
        "roles" | "extensions" | "types" | "privileges" | "import" | "export" => return None,
        "source" => CommandInfo {
            usage: "source <table-or-view> [-v] [-x]",
            description: "Show a table or view definition",
            flags: "-v --view, -x --system, -h --help",
            examples: "source main.items\nsource active_items -v",
            ..info
        },
        "describe" => CommandInfo {
            description: "Inspect a table, view, or schema",
            flags: "-s --schema, -t --table, -v --view, -r --relation, -x --system, -h --help",
            examples: "describe main.items\ndescribe main -s",
            ..info
        },
        "tables" => CommandInfo {
            description: "List tables",
            examples: "tables\ntables items",
            ..info
        },
        "views" => CommandInfo {
            description: "List views",
            ..info
        },
        "functions" => CommandInfo {
            usage: "functions [filter]",
            description: "List SQLite functions",
            flags: "-h --help",
            examples: "functions\nfunctions json",
            ..info
        },
        "schemas" => CommandInfo {
            usage: "schemas [filter]",
            flags: "-h --help",
            examples: "schemas\nschemas main",
            ..info
        },
        _ => info,
    })
}

const DATABASES: &str = "
    select name as schema, file from pragma_database_list
    where instr(lower(name), lower(?1)) > 0 order by seq
";
const RELATIONS: &str = "
    select schema, name, type as kind, ncol as columns, wr as without_rowid, strict
    from pragma_table_list
    where (?1 or (type <> 'shadow' and name not glob 'sqlite_*'))
      and (case when ?2 then type = 'view' else type <> 'view' end)
      and (instr(lower(name), lower(?3)) > 0
           or instr(lower(schema || '.' || name), lower(?3)) > 0)
    order by schema, name
";
const RELATION_CANDIDATES: &str = "
    select schema, name, type as kind
    from pragma_table_list
    where (?1 or (type <> 'shadow' and name not glob 'sqlite_*'))
      and (?2 is null or schema = ?2 collate nocase)
      and (?3 is null or (type = 'view') = ?3)
      and (case when ?4 then name = ?5 collate nocase
                else instr(lower(name), lower(?5)) > 0 end)
    order by schema, name
";

pub(super) async fn connection_output(pool: &SqlitePool) -> AppResult<Vec<MetaSection>> {
    let rows = sqlx::query(
        "select 'SQLite' as engine, sqlite_version() as version, \
         case when file = '' then '(memory)' else file end as database \
         from pragma_database_list where name = 'main'",
    )
    .fetch_all(pool)
    .await?;
    Ok(vec![section(
        "Connection",
        ResultGrid::from_sqlite_rows(&rows)?,
    )])
}

pub(super) async fn list_output(
    pool: &SqlitePool,
    kind: ListKind,
    filter: &str,
    system: bool,
) -> AppResult<Vec<MetaSection>> {
    let (title, rows) = match kind {
        ListKind::Schemas | ListKind::Databases => (
            if kind == ListKind::Schemas {
                "Schemas"
            } else {
                "Databases"
            },
            sqlx::query(DATABASES).bind(filter).fetch_all(pool).await?,
        ),
        ListKind::Tables | ListKind::Views => (
            if kind == ListKind::Tables {
                "Tables"
            } else {
                "Views"
            },
            sqlx::query(RELATIONS)
                .bind(system)
                .bind(kind == ListKind::Views)
                .bind(filter)
                .fetch_all(pool)
                .await?,
        ),
        ListKind::Functions => (
            "Functions",
            sqlx::query(
                "select distinct name, narg as arguments, builtin from pragma_function_list \
                 where instr(lower(name), lower(?1)) > 0 order by name, arguments",
            )
            .bind(filter)
            .fetch_all(pool)
            .await?,
        ),
        _ => {
            return Err(AppError::message(
                "this list command is not available on SQLite",
            ));
        }
    };
    Ok(vec![section(title, ResultGrid::from_sqlite_rows(&rows)?)])
}

async fn relations(
    pool: &SqlitePool,
    target: &ObjectTarget,
    view: Option<bool>,
    system: bool,
    exact: bool,
) -> AppResult<Vec<Candidate>> {
    if target.signature.is_some() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query(RELATION_CANDIDATES)
        .bind(system)
        .bind(target.schema.as_deref())
        .bind(view)
        .bind(exact)
        .bind(&target.name)
        .fetch_all(pool)
        .await?;
    rows.into_iter()
        .map(|row| {
            Ok(Candidate {
                schema: row.try_get("schema")?,
                name: row.try_get("name")?,
                kind: row.try_get("kind")?,
                category: "relation".to_owned(),
                detail: String::new(),
                oid: 0,
            })
        })
        .collect::<Result<_, sqlx::Error>>()
        .map_err(Into::into)
}

pub(super) async fn describe_output(
    pool: &SqlitePool,
    raw_target: &str,
    kind: ObjectKindFilter,
    system: bool,
) -> AppResult<Vec<MetaSection>> {
    let target = parse_object_target(raw_target);
    let view = match kind {
        ObjectKindFilter::Any | ObjectKindFilter::Relation => None,
        ObjectKindFilter::Table => Some(false),
        ObjectKindFilter::View => Some(true),
        ObjectKindFilter::Schema => {
            let rows = sqlx::query(
                "select name as schema, file from pragma_database_list where name = ?1 collate nocase",
            )
            .bind(target.name)
            .fetch_all(pool)
            .await?;
            return Ok(if rows.is_empty() {
                vec![section("Candidates", candidates_grid(&[], raw_target))]
            } else {
                vec![section("Schema", ResultGrid::from_sqlite_rows(&rows)?)]
            });
        }
        _ => {
            return Err(AppError::message(
                "SQLite describe supports tables, views, and schemas",
            ));
        }
    };
    let matches = relations(pool, &target, view, system, true).await?;
    let [relation] = matches.as_slice() else {
        return candidate_sections(pool, raw_target, &target, view, system, matches).await;
    };

    let columns = sqlx::query(
        r#"select name, type, "notnull" as not_null, dflt_value as default_value,
                  pk as primary_key_order, hidden
           from pragma_table_xinfo(?1, ?2) order by cid"#,
    )
    .bind(&relation.name)
    .bind(&relation.schema)
    .fetch_all(pool)
    .await?;
    let mut sections = vec![
        section(
            "Relation",
            ResultGrid::from_records(
                ["schema", "name", "kind"],
                [[&relation.schema, &relation.name, &relation.kind]],
            ),
        ),
        section("Columns", ResultGrid::from_sqlite_rows(&columns)?),
    ];
    if relation.kind != "view" {
        let indexes = sqlx::query(
            r#"select name, "unique", origin, partial from pragma_index_list(?1, ?2) order by seq"#,
        )
        .bind(&relation.name)
        .bind(&relation.schema)
        .fetch_all(pool)
        .await?;
        let foreign_keys = sqlx::query(
            r#"select "from", "table", "to", on_update, on_delete
               from pragma_foreign_key_list(?1, ?2) order by id, seq"#,
        )
        .bind(&relation.name)
        .bind(&relation.schema)
        .fetch_all(pool)
        .await?;
        sections.push(section("Indexes", ResultGrid::from_sqlite_rows(&indexes)?));
        sections.push(section(
            "Foreign keys",
            ResultGrid::from_sqlite_rows(&foreign_keys)?,
        ));
    }
    Ok(sections)
}

pub(super) async fn source_output(
    pool: &SqlitePool,
    raw_target: &str,
    kind: SourceKindFilter,
    system: bool,
) -> AppResult<Vec<MetaSection>> {
    let view = match kind {
        SourceKindFilter::Any => None,
        SourceKindFilter::View => Some(true),
        SourceKindFilter::Function => {
            return Err(AppError::message("SQLite source supports tables and views"));
        }
    };
    let target = parse_object_target(raw_target);
    let matches = relations(pool, &target, view, system, true).await?;
    let [relation] = matches.as_slice() else {
        return candidate_sections(pool, raw_target, &target, view, system, matches).await;
    };

    // Schema names are identifiers, not values. Quote even "simple" names
    // because SQLite and PostgreSQL don't share the same reserved words.
    let schema = relation.schema.replace('"', "\"\"");
    let sql = format!(
        "select sql from \"{schema}\".sqlite_schema where name = ?1 and type in ('table', 'view')"
    );
    let rows = sqlx::query(AssertSqlSafe(sql))
        .bind(&relation.name)
        .fetch_all(pool)
        .await?;
    Ok(vec![section(
        "Source",
        ResultGrid::from_sqlite_rows(&rows)?,
    )])
}

async fn candidate_sections(
    pool: &SqlitePool,
    raw_target: &str,
    target: &ObjectTarget,
    view: Option<bool>,
    system: bool,
    matches: Vec<Candidate>,
) -> AppResult<Vec<MetaSection>> {
    let matches = if matches.is_empty() {
        relations(pool, target, view, system, false).await?
    } else {
        matches
    };
    Ok(vec![section(
        "Candidates",
        candidates_grid(&matches, raw_target),
    )])
}
