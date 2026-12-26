pub mod identifiers;
mod migrations;
pub mod worker;
pub use migrations::{
    MigrationError, apply_migrations_through, migration_inventory, schema_version, verify_schema,
};
use rusqlite::Connection;
use std::path::Path;

/// Explicit-path-only database boundary. Startup does not call this until storage is enabled.
pub fn open_database(path: &Path) -> Result<Connection, Box<dyn std::error::Error + Send + Sync>> {
    let is_memory = path == Path::new(":memory:");
    if !is_memory
        && let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    let connection = Connection::open(path)?;
    let pragmas = if is_memory {
        "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000; PRAGMA temp_store = MEMORY; PRAGMA cache_size = -16384;"
    } else {
        "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000; PRAGMA temp_store = MEMORY; PRAGMA cache_size = -16384; PRAGMA wal_autocheckpoint = 4000; PRAGMA mmap_size = 67108864;"
    };
    connection.execute_batch(pragmas)?;
    Ok(connection)
}

/// Open a read-only WAL connection for concurrent read queries on an already opened file-backed DB.
pub fn open_read_database(
    path: &Path,
) -> Result<Connection, Box<dyn std::error::Error + Send + Sync>> {
    use rusqlite::OpenFlags;
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    connection.execute_batch(
        "PRAGMA query_only = ON; PRAGMA busy_timeout = 5000; PRAGMA temp_store = MEMORY; PRAGMA cache_size = -8192; PRAGMA mmap_size = 67108864;",
    )?;
    Ok(connection)
}
pub fn migrate_database(connection: &Connection) -> Result<(), MigrationError> {
    apply_migrations_through(
        connection,
        migration_inventory().iter().map(|m| m.0).max().unwrap_or(0),
    )?;
    verify_schema(connection).map_err(|source| MigrationError {
        id: 0,
        name: "verify_schema".into(),
        source,
    })?;
    Ok(())
}

pub mod schema;

pub mod sqlite_shim;

pub mod index;
