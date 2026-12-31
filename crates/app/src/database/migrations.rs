use diesel::migration::MigrationSource;
use diesel::prelude::*;
use diesel::sql_types::{Bool, Integer, Text};
use diesel::sqlite::Sqlite;
use diesel_migrations::{EmbeddedMigrations, MigrationHarness as _, embed_migrations};

use super::{DatabaseError, Result, timing};

pub(super) const MIGRATIONS: EmbeddedMigrations = embed_migrations!();
const APPLICATION_ID: i32 = 0x534F_554C;

#[derive(QueryableByName)]
struct Identity {
    #[diesel(sql_type = Integer)]
    application_id: i32,
    #[diesel(sql_type = Bool)]
    has_ledger: bool,
    #[diesel(sql_type = Bool)]
    has_foreign_keys: bool,
}

#[derive(QueryableByName)]
struct Check {
    #[diesel(sql_type = Text)]
    integrity_check: String,
    #[diesel(sql_type = Bool)]
    has_valid_keys: bool,
}

pub(super) fn needs_upgrade(connection: &mut SqliteConnection) -> Result<bool> {
    let identity = diesel::sql_query(
        "SELECT application_id, foreign_keys AS has_foreign_keys, EXISTS (
            SELECT 1 FROM sqlite_schema
            WHERE type='table' AND name='__diesel_schema_migrations'
         ) AS has_ledger FROM pragma_application_id, pragma_foreign_keys",
    )
    .get_result::<Identity>(timing::named(connection, "database_identity"))
    .map_err(|_| DatabaseError::Unrecognized)?;
    if identity.application_id != APPLICATION_ID
        || !identity.has_ledger
        || !identity.has_foreign_keys
    {
        return Err(DatabaseError::Unrecognized);
    }
    let mut expected = MigrationSource::<Sqlite>::migrations(&MIGRATIONS)
        .map_err(|_| DatabaseError::Migration)?
        .iter()
        .map(|migration| migration.name().version().to_string())
        .collect::<Vec<_>>();
    expected.sort_unstable();
    let mut applied = connection
        .applied_migrations()
        .map_err(|_| DatabaseError::Unrecognized)?
        .into_iter()
        .map(|version| version.to_string())
        .collect::<Vec<_>>();
    applied.sort_unstable();
    if applied.is_empty() || !expected.starts_with(&applied) {
        return Err(DatabaseError::Unsupported);
    }
    Ok(expected.len() > applied.len())
}

pub(super) fn apply(connection: &mut SqliteConnection) -> Result<()> {
    connection.immediate_transaction(|connection| {
        let pending = connection
            .pending_migrations(MIGRATIONS)
            .map_err(|_| DatabaseError::Migration)?;
        let migration_count = pending.len();
        for migration in pending {
            let version = connection
                .run_migration(migration.as_ref())
                .map_err(|_| DatabaseError::Migration)?;
            if version == diesel::migration::MigrationVersion::from("20261223000100") {
                super::history::backfill(connection)?;
            }
        }
        verify(connection)?;
        tracing::info!(
            event = "storage.migrated",
            migration_count,
            "applied library migrations"
        );
        Ok(())
    })
}

pub(super) fn verify(connection: &mut SqliteConnection) -> Result<()> {
    needs_upgrade(connection)?;
    let check = diesel::sql_query(
        "SELECT integrity_check, NOT EXISTS (SELECT 1 FROM pragma_foreign_key_check) AS has_valid_keys
         FROM pragma_integrity_check"
    ).get_result::<Check>(timing::named(connection, "verify_database"))?;
    if check.integrity_check == "ok" && check.has_valid_keys {
        Ok(())
    } else {
        Err(DatabaseError::InvalidData)
    }
}
