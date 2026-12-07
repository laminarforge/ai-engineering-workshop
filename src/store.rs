use super::*;
use rusqlite::{OpenFlags, TransactionBehavior};

const CALENDAR_ID: i32 = 0x4f41434c;
const CALENDAR_SCHEMA: &str = include_str!("calendar.sql");

#[derive(Clone, Copy, PartialEq)]
pub enum Access {
    Operator,
    Calendar,
    Isolated,
}

fn flags() -> OpenFlags {
    OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW
}

pub fn open(path: &Path, access: Access) -> Result<Connection> {
    let mut c = Connection::open_with_flags(path, flags())?;
    c.busy_timeout(Duration::from_secs(5))?;
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let id: i32 = tx.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    ensure!(
        id == 0 || id == CALENDAR_ID,
        "unrecognized SQLite application ID"
    );
    if access == Access::Isolated || id == CALENDAR_ID {
        ensure!(
            access != Access::Operator,
            "operator commands require an operator database"
        );
        if id == 0 {
            let objects: i64 = tx.query_row(
                "SELECT count(*) FROM sqlite_schema WHERE name NOT GLOB 'sqlite_*'",
                [],
                |r| r.get(0),
            )?;
            let pages: i64 = tx.query_row("PRAGMA page_count", [], |r| r.get(0))?;
            let revision: i64 = tx.query_row("PRAGMA schema_version", [], |r| r.get(0))?;
            ensure!(
                objects == 0 && pages <= 1 && revision == 0,
                "isolated voice service requires a new or dedicated calendar store; use export-calendar for existing data"
            );
            tx.pragma_update(None, "application_id", CALENDAR_ID)?;
        }
        let unexpected: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name NOT GLOB 'sqlite_*'
             AND NOT ((type='table' AND name IN ('slots','calls','voice_admissions','voice_model_usage'))
                 OR (type='index' AND name IN ('voice_admissions_started','voice_model_usage_reserved'))))",
            [], |row| row.get(0))?;
        ensure!(
            !unexpected,
            "dedicated calendar contains unexpected schema objects"
        );
        tx.execute_batch(CALENDAR_SCHEMA)?;
    } else {
        // Preserve combined databases for existing CLI and single-process deployments.
        tx.execute_batch(include_str!("schema.sql"))?;
        tx.execute_batch(CALENDAR_SCHEMA)?;
    }
    tx.commit()?;
    Ok(c)
}

pub fn export_calendar(source: &Path, destination: &Path) -> Result<()> {
    ensure!(!destination.exists(), "destination already exists");
    let source = source
        .canonicalize()
        .context("open existing source database")?;
    let mut uri = reqwest::Url::from_file_path(&source)
        .map_err(|_| anyhow::anyhow!("invalid source path"))?;
    uri.query_pairs_mut().append_pair("mode", "ro");
    let directory = destination
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let temp = tempfile::NamedTempFile::new_in(directory)?;
    {
        let mut c = Connection::open_with_flags(temp.path(), flags() | OpenFlags::SQLITE_OPEN_URI)?;
        c.busy_timeout(Duration::from_secs(5))?;
        c.execute("ATTACH DATABASE ? AS previous", [uri.as_str()])?;
        let tx = c.transaction()?;
        tx.execute_batch(CALENDAR_SCHEMA)?;
        tx.pragma_update(Some("main"), "application_id", CALENDAR_ID)?;
        for (table, columns, required) in [
            ("slots", "start,booked_call", true),
            ("calls", "sid,offers,pending", true),
            ("voice_admissions", "sid,caller_key,started,turns", false),
            ("voice_model_usage", "sid,reserved", false),
        ] {
            let present: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM previous.sqlite_schema WHERE type='table' AND name=?)",
                [table],
                |r| r.get(0),
            )?;
            ensure!(present || !required, "source is missing the {table} table");
            if present {
                // Table and column names are a fixed projection of public-service state.
                tx.execute(&format!("INSERT INTO main.{table} ({columns}) SELECT {columns} FROM previous.{table}"),[])?;
            }
        }
        tx.commit()?;
    }
    temp.as_file().sync_all()?;
    temp.persist_noclobber(destination)?;
    println!(
        "Created dedicated calendar store at {}",
        destination.display()
    );
    Ok(())
}
