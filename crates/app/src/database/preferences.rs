pub(super) mod schema;
#[cfg(test)]
mod tests;

use diesel::prelude::*;

use super::{DatabaseError, Result, new_id, now_ms, timing};
use crate::configuration::{Configuration, UpdatePreferences};
use crate::performance::HistoryRange;
use schema::{application_settings as app, profile_settings as settings, profiles};

pub(crate) fn load(connection: &mut SqliteConnection) -> Result<(String, Configuration)> {
    connection.transaction(|connection| {
        let active = app::table
            .select((
                app::active_profile_id,
                app::sidebar_collapsed,
                app::performance_range_seconds,
                app::mute_update_dialog,
                app::skipped_update_version,
            ))
            .filter(app::deleted_at.is_null())
            .first::<(String, bool, i32, bool, Option<String>)>(timing::named(
                connection,
                "app_settings",
            ))
            .optional()?;
        let Some((profile_id, collapsed, seconds, is_dialog_muted, skipped_version)) = active
        else {
            return create_profile(connection);
        };
        if !uuid::Uuid::try_parse(&profile_id).is_ok_and(|id| id.to_string() == profile_id) {
            return Err(DatabaseError::InvalidData);
        }
        profiles::table
            .find(&profile_id)
            .filter(profiles::deleted_at.is_null())
            .select(profiles::id)
            .first::<String>(timing::named(connection, "active_profile"))?;
        let (should_save_match_history, should_process_directories, should_backfill_matches) =
            settings::table
                .filter(settings::profile_id.eq(&profile_id))
                .filter(settings::deleted_at.is_null())
                .select((
                    settings::save_match_history,
                    settings::process_directories,
                    settings::backfill_matches,
                ))
                .first::<(bool, bool, bool)>(timing::named(connection, "profile_settings"))?;
        let performance_range = HistoryRange::ALL
            .into_iter()
            .find(|range| i32::try_from(range.duration.as_secs()) == Ok(seconds))
            .ok_or(DatabaseError::InvalidData)?;
        Ok((
            profile_id,
            Configuration {
                is_sidebar_collapsed: collapsed,
                updates: UpdatePreferences {
                    is_dialog_muted,
                    skipped_version,
                },
                performance_range,
                should_save_match_history,
                should_process_directories,
                should_backfill_matches,
            },
        ))
    })
}

pub(crate) fn save(
    connection: &mut SqliteConnection,
    profile_id: &str,
    after: &Configuration,
) -> Result<()> {
    connection.transaction(|connection| {
        let (active, before) = load(connection)?;
        if active != profile_id {
            return Err(DatabaseError::InvalidData);
        }
        if &before == after {
            return Ok(());
        }
        let time = now_ms()?;
        if before.is_sidebar_collapsed != after.is_sidebar_collapsed
            || before.performance_range != after.performance_range
            || before.updates != after.updates
        {
            diesel::update(app::table.filter(app::active_profile_id.eq(profile_id)))
                .set((
                    app::sidebar_collapsed.eq(after.is_sidebar_collapsed),
                    app::performance_range_seconds.eq(history_seconds(after.performance_range)?),
                    app::mute_update_dialog.eq(after.updates.is_dialog_muted),
                    app::skipped_update_version.eq(after.updates.skipped_version.as_deref()),
                    app::updated_at.eq(time),
                ))
                .execute(timing::named(connection, "update_app_settings"))?;
        }
        if before.should_save_match_history != after.should_save_match_history
            || before.should_process_directories != after.should_process_directories
            || before.should_backfill_matches != after.should_backfill_matches
        {
            diesel::update(settings::table.filter(settings::profile_id.eq(profile_id)))
                .set((
                    settings::save_match_history.eq(after.should_save_match_history),
                    settings::process_directories.eq(after.should_process_directories),
                    settings::backfill_matches.eq(after.should_backfill_matches),
                    settings::updated_at.eq(time),
                ))
                .execute(timing::named(connection, "update_profile_settings"))?;
        }
        Ok(())
    })
}

fn create_profile(connection: &mut SqliteConnection) -> Result<(String, Configuration)> {
    let profile_id = new_id();
    let time = now_ms()?;
    let config = Configuration::default();
    diesel::insert_into(profiles::table)
        .values((
            profiles::id.eq(&profile_id),
            profiles::label.eq("Local"),
            profiles::created_at.eq(time),
            profiles::updated_at.eq(time),
        ))
        .execute(timing::named(connection, "create_profile"))?;
    diesel::insert_into(app::table)
        .values((
            app::id.eq(new_id()),
            app::singleton.eq(1),
            app::active_profile_id.eq(&profile_id),
            app::sidebar_collapsed.eq(config.is_sidebar_collapsed),
            app::performance_range_seconds.eq(history_seconds(config.performance_range)?),
            app::created_at.eq(time),
            app::updated_at.eq(time),
        ))
        .execute(timing::named(connection, "create_app_settings"))?;
    diesel::insert_into(settings::table)
        .values((
            settings::id.eq(new_id()),
            settings::profile_id.eq(&profile_id),
            settings::save_match_history.eq(config.should_save_match_history),
            settings::process_directories.eq(config.should_process_directories),
            settings::backfill_matches.eq(config.should_backfill_matches),
            settings::created_at.eq(time),
            settings::updated_at.eq(time),
        ))
        .execute(timing::named(connection, "create_profile_settings"))?;
    Ok((profile_id, config))
}

fn history_seconds(range: HistoryRange) -> Result<i32> {
    i32::try_from(range.duration.as_secs()).map_err(|_| DatabaseError::InvalidData)
}
