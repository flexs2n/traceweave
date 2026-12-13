//! PostgreSQL backend configuration and embedded dual-migration DDL (Step 8 T2, SDD §22).
//!
//! TraceWeave stays zero-config SQLite-first for local development while
//! shipping a validated PostgreSQL DDL (`migrations/postgres/0001_init_up.sql`)
//! and explicit DSN configuration for team/enterprise deployments.

use ccc_domain::CccError;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Embedded PostgreSQL initial schema mirroring SQLite `0001`..`0004`.
pub const POSTGRES_INIT_SQL: &str = include_str!("../../../migrations/postgres/0001_init_up.sql");

/// Storage backend selection (SDD §22).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "backend", rename_all = "snake_case")]
pub enum StorageBackendConfig {
    /// Local zero-config SQLite database (default).
    Sqlite { path: PathBuf },
    /// Team/enterprise PostgreSQL deployment.
    Postgres { url: String, max_connections: u32 },
}

impl StorageBackendConfig {
    /// Parses a storage URI or filesystem path into a validated backend config.
    ///
    /// - `postgres://...` or `postgresql://...` -> `StorageBackendConfig::Postgres`
    /// - anything else -> `StorageBackendConfig::Sqlite`
    pub fn from_uri_or_path(spec: &str, max_connections: u32) -> Result<Self, CccError> {
        let trimmed = spec.trim();
        if trimmed.is_empty() {
            return Err(CccError::invalid_request(
                "storage backend path or URL must not be empty",
            ));
        }
        if trimmed.starts_with("postgres://") || trimmed.starts_with("postgresql://") {
            validate_postgres_dsn(trimmed)?;
            Ok(Self::Postgres {
                url: trimmed.to_string(),
                max_connections: max_connections.clamp(1, 128),
            })
        } else {
            Ok(Self::Sqlite {
                path: PathBuf::from(trimmed),
            })
        }
    }
}

/// Validates that a PostgreSQL connection string has scheme, host, and database name.
pub fn validate_postgres_dsn(dsn: &str) -> Result<(), CccError> {
    let rest = dsn
        .strip_prefix("postgres://")
        .or_else(|| dsn.strip_prefix("postgresql://"))
        .ok_or_else(|| {
            CccError::invalid_request("PostgreSQL URL must start with postgres:// or postgresql://")
        })?;
    let host_and_path = rest.rsplit('@').next().unwrap_or(rest);
    let (host_port, db_part) = host_and_path.split_once('/').ok_or_else(|| {
        CccError::invalid_request("PostgreSQL URL must include a `/<database>` path segment")
    })?;
    let host = host_port.split(':').next().unwrap_or("");
    let db = db_part.split('?').next().unwrap_or("");
    if host.is_empty() || db.is_empty() {
        return Err(CccError::invalid_request(
            "PostgreSQL URL must specify both a non-empty host and database name",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postgres_ddl_contains_all_core_and_governance_tables() {
        for table in [
            "CREATE TABLE IF NOT EXISTS search_fts",
            "USING GIN (term_tsv)",
            "CREATE TABLE IF NOT EXISTS repositories",
            "CREATE TABLE IF NOT EXISTS snapshots",
            "CREATE TABLE IF NOT EXISTS files",
            "CREATE TABLE IF NOT EXISTS symbols",
            "CREATE TABLE IF NOT EXISTS dependency_edges",
            "CREATE TABLE IF NOT EXISTS claims",
            "CREATE TABLE IF NOT EXISTS jobs",
            "CREATE TABLE IF NOT EXISTS workspaces",
            "CREATE TABLE IF NOT EXISTS workspace_members",
            "CREATE TABLE IF NOT EXISTS audit_events",
        ] {
            assert!(
                POSTGRES_INIT_SQL.contains(table),
                "PostgreSQL DDL missing expected fragment: {table}"
            );
        }
    }

    #[test]
    fn backend_config_parses_sqlite_and_validates_postgres_dsn() {
        let local = StorageBackendConfig::from_uri_or_path("/tmp/ccc.db", 16).unwrap();
        assert!(matches!(local, StorageBackendConfig::Sqlite { .. }));

        let pg = StorageBackendConfig::from_uri_or_path(
            "postgresql://ccc:secret@db.internal:5432/traceweave?sslmode=require",
            32,
        )
        .unwrap();
        assert_eq!(
            pg,
            StorageBackendConfig::Postgres {
                url: "postgresql://ccc:secret@db.internal:5432/traceweave?sslmode=require".into(),
                max_connections: 32
            }
        );

        assert!(StorageBackendConfig::from_uri_or_path("postgres://localhost", 8).is_err());
        assert!(StorageBackendConfig::from_uri_or_path("postgres:///traceweave", 8).is_err());
        assert!(StorageBackendConfig::from_uri_or_path("", 8).is_err());
    }
}
