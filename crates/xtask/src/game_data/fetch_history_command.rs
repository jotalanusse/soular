#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use soular_ids::{DepotManifestId, GameVersion};
use soular_store::Stores;

use super::fetch_libraries_command::{FetchOutcome, LibraryFetch};
use crate::cli::FetchHistoryArguments;
use crate::depot_fetcher::DepotFetcher;
use crate::depot_manifest::{DepotManifest, depot_manifest_at};
use crate::error::{FileError, LibraryError, ManifestMismatch, XtaskError};
use crate::fork::{Fork, ForkCommit};
use crate::library_store::LibraryStore;
use crate::paths::{FETCHER_WORK_DIRECTORY, LIBRARY_STAGING_DIRECTORY, STEAMDB_LIST_FILE_NAME};

const SECONDS_PER_DAY: i64 = 86_400;

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

#[derive(Debug, Clone, PartialEq, Eq)]
struct PublishedManifest {
    published_at: i64,
    manifest_id: DepotManifestId,
}

struct HistoryFetch<'paths> {
    fetch: &'paths LibraryFetch<'paths>,
    steamdb_list: &'paths Path,
    arguments: &'paths FetchHistoryArguments,
    fetcher: Option<&'paths DepotFetcher<'paths>>,
}

impl HistoryFetch<'_> {
    fn run(&self, progress: &mut impl Write) -> Result<(), XtaskError> {
        let plan = self.plan(progress)?;
        if self.arguments.is_check_only {
            for (game_version, manifest_id) in &plan.selected {
                say(progress, &format!("{game_version}: manifest {manifest_id}"));
            }
            return Ok(());
        }
        match self.fetcher {
            Some(fetcher) => self.download_batched(&plan, fetcher, progress),
            None => self.download(&plan, progress),
        }
    }

    fn download_batched(
        &self,
        plan: &Plan,
        fetcher: &DepotFetcher<'_>,
        progress: &mut impl Write,
    ) -> Result<(), XtaskError> {
        let stored = self.fetch.store.versions()?;
        let mut pending = Vec::new();
        for selected in &plan.selected {
            if stored.get(&selected.0) != Some(&selected.1)
                || !self.fetch.store.has_all_source_libraries(selected.0)?
            {
                pending.push(selected);
            }
        }
        say(
            progress,
            &format!(
                "{} versions already in the store, {} to fetch in batches of {}",
                plan.selected.len() - pending.len(),
                pending.len(),
                self.arguments.versions_per_batch
            ),
        );
        let mut totals = BatchCounts::default();
        for (index, batch) in pending
            .chunks(self.arguments.versions_per_batch.max(1))
            .enumerate()
        {
            let counts = self.fetch_batch(plan, fetcher, batch)?;
            say(
                progress,
                &format!(
                    "batch {}: {} versions stored, {} not served by Steam, {} failed (last {})",
                    index + 1,
                    counts.stored,
                    counts.refused.len(),
                    counts.failed_versions.len(),
                    batch
                        .last()
                        .map_or_else(String::new, |(game_version, _)| game_version.to_string())
                ),
            );
            totals.stored += counts.stored;
            totals.refused.extend(counts.refused);
            totals.failed_versions.extend(counts.failed_versions);
        }
        say(
            progress,
            &format!(
                "done: {} versions stored, {} not served by Steam{}, {} failed{}",
                totals.stored,
                totals.refused.len(),
                refused_range(&totals.refused),
                totals.failed_versions.len(),
                refused_range(&totals.failed_versions)
            ),
        );
        Ok(())
    }

    fn fetch_batch(
        &self,
        plan: &Plan,
        fetcher: &DepotFetcher<'_>,
        batch: &[&(GameVersion, DepotManifestId)],
    ) -> Result<BatchCounts, XtaskError> {
        let mut counts = BatchCounts::default();
        let mut unlisted: Vec<DepotManifestId> = batch
            .iter()
            .filter(|(game_version, _)| !plan.recorded.contains_key(game_version))
            .map(|&&(_, manifest_id)| manifest_id)
            .collect();
        unlisted.sort();
        unlisted.dedup();
        let listings = if unlisted.is_empty() {
            BTreeMap::new()
        } else {
            fetcher.listings(&unlisted)?
        };
        let mut resolved = Vec::with_capacity(batch.len());
        for (game_version, manifest_id) in batch {
            let manifest = match plan.recorded.get(game_version) {
                Some(manifest) => Some(manifest.clone()),
                None => listings.get(manifest_id).cloned().flatten(),
            };
            match manifest {
                Some(manifest) => resolved.push((*game_version, manifest)),
                None => counts.refused.push(*game_version),
            }
        }
        let outcome = super::batch_fetch::fetch_and_store(self.fetch.store, fetcher, resolved)?;
        counts.stored += outcome.stored_version_count;
        counts.failed_versions.extend(outcome.failed_versions);
        Ok(counts)
    }

    fn plan(&self, progress: &mut impl Write) -> Result<Plan, XtaskError> {
        let commits = self.fetch.fork.version_commits()?;
        let mut recorded = BTreeMap::new();
        for (&version, commit) in &commits {
            if self.requested(version)
                && let Some(manifest) = depot_manifest_at(self.fetch.fork, version, commit)?
            {
                recorded.insert(version, manifest);
            }
        }
        if self.arguments.steamdb_list.is_none()
            && let Some(selected) = recorded_versions(
                commits
                    .keys()
                    .copied()
                    .filter(|version| self.requested(*version)),
                &recorded,
            )
        {
            say(
                progress,
                &format!(
                    "{} versions selected from recorded Windows manifests",
                    selected.len()
                ),
            );
            return Ok(Plan { selected, recorded });
        }
        self.infer_from_publications(&commits, recorded, progress)
    }

    fn requested(&self, version: GameVersion) -> bool {
        self.arguments.first.is_none_or(|first| version >= first)
            && self.arguments.last.is_none_or(|last| version <= last)
    }

    fn infer_from_publications(
        &self,
        commits: &BTreeMap<GameVersion, ForkCommit>,
        mut recorded: BTreeMap<GameVersion, DepotManifest>,
        progress: &mut impl Write,
    ) -> Result<Plan, XtaskError> {
        for (&version, commit) in commits {
            if !self.requested(version)
                && let Some(manifest) = depot_manifest_at(self.fetch.fork, version, commit)?
            {
                recorded.insert(version, manifest);
            }
        }
        let text = std::fs::read_to_string(self.steamdb_list).map_err(|source| {
            FileError::FileUnreadable {
                path: self.steamdb_list.to_path_buf(),
                source,
            }
        })?;
        let published = parse_steamdb_list(&text);
        if published.is_empty() {
            return Err(LibraryError::InvalidSteamDbList {
                path: self.steamdb_list.to_path_buf(),
            }
            .into());
        }
        let mapped = map_versions(commits, &published);
        let mismatches: Vec<ManifestMismatch> = recorded
            .iter()
            .filter(|(game_version, manifest)| {
                mapped.get(*game_version) != Some(&manifest.manifest_id)
            })
            .map(|(game_version, manifest)| ManifestMismatch {
                game_version: *game_version,
                fork_manifest_id: manifest.manifest_id,
                mapped_manifest_id: mapped.get(game_version).copied(),
            })
            .collect();
        if !mismatches.is_empty() {
            return Err(LibraryError::InvalidManifestRule { mismatches }.into());
        }
        let selected: Vec<(GameVersion, DepotManifestId)> = mapped
            .into_iter()
            .filter(|(version, _)| self.requested(*version))
            .collect();
        say(
            progress,
            &format!(
                "{} SteamDB manifests, {} fork versions; the rule agrees with all {} versions whose manifest the fork records; {} versions selected",
                published.len(),
                commits.len(),
                recorded.len(),
                selected.len()
            ),
        );
        Ok(Plan { selected, recorded })
    }

    fn download(&self, plan: &Plan, progress: &mut impl Write) -> Result<(), XtaskError> {
        let stored = self.fetch.store.versions()?;
        let mut refused = Vec::new();
        let (mut present_count, mut downloaded_count, mut unchanged_count) = (0, 0, 0);
        for (game_version, manifest_id) in &plan.selected {
            if stored.get(game_version) == Some(manifest_id) {
                present_count += 1;
                continue;
            }
            let manifest = match plan.recorded.get(game_version) {
                Some(manifest) => Some(manifest.clone()),
                None => self.fetch.listing(*manifest_id)?,
            };
            let Some(manifest) = manifest else {
                say(
                    progress,
                    &format!("{game_version}: manifest {manifest_id} not served by Steam, skipped"),
                );
                refused.push(*game_version);
                continue;
            };
            match self
                .fetch
                .store_manifest(*game_version, &manifest, progress)?
            {
                FetchOutcome::Downloaded { library_count } => {
                    downloaded_count += 1;
                    say(
                        progress,
                        &format!(
                            "{game_version}: manifest {manifest_id}, {library_count} libraries downloaded"
                        ),
                    );
                }
                FetchOutcome::AlreadyPresent | FetchOutcome::NoManifest => {
                    unchanged_count += 1;
                    say(
                        progress,
                        &format!(
                            "{game_version}: manifest {manifest_id}, every library already stored"
                        ),
                    );
                }
            }
        }
        say(
            progress,
            &format!(
                "done: {present_count} already in the store, {downloaded_count} downloaded, {unchanged_count} needing no download, {} not served by Steam{}",
                refused.len(),
                refused_range(&refused)
            ),
        );
        Ok(())
    }
}

#[derive(Debug, Default)]
struct BatchCounts {
    stored: usize,
    refused: Vec<GameVersion>,
    failed_versions: Vec<GameVersion>,
}

struct Plan {
    selected: Vec<(GameVersion, DepotManifestId)>,
    recorded: BTreeMap<GameVersion, DepotManifest>,
}

pub(crate) fn fetch_history(
    workspace_root: &Path,
    arguments: &FetchHistoryArguments,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    let fork = Fork::new(&arguments.fork.fork, &arguments.fork.revision);
    let store = LibraryStore::new(Stores::in_workspace(workspace_root).root());
    let fetch = LibraryFetch {
        fork: &fork,
        store: &store,
        staging_root: &workspace_root.join(LIBRARY_STAGING_DIRECTORY),
        steam_login: &arguments.steam_login,
    };
    let steamdb_list = arguments
        .steamdb_list
        .clone()
        .unwrap_or_else(|| default_steamdb_list(workspace_root));
    let work_root = workspace_root.join(FETCHER_WORK_DIRECTORY);
    let fetcher = match arguments.depot_fetcher.as_deref() {
        Some(program) if !arguments.is_check_only => Some(DepotFetcher {
            program,
            steam_username: arguments.steam_login.steam_username()?,
            work_root: &work_root,
        }),
        _ => None,
    };
    HistoryFetch {
        fetch: &fetch,
        steamdb_list: &steamdb_list,
        arguments,
        fetcher: fetcher.as_ref(),
    }
    .run(output)
}

fn default_steamdb_list(workspace_root: &Path) -> PathBuf {
    workspace_root.join(STEAMDB_LIST_FILE_NAME)
}

fn recorded_versions(
    versions: impl Iterator<Item = GameVersion>,
    recorded: &BTreeMap<GameVersion, DepotManifest>,
) -> Option<Vec<(GameVersion, DepotManifestId)>> {
    versions
        .map(|version| {
            recorded
                .get(&version)
                .map(|manifest| (version, manifest.manifest_id))
        })
        .collect()
}

fn parse_steamdb_list(text: &str) -> Vec<PublishedManifest> {
    let mut published: Vec<PublishedManifest> = text.lines().filter_map(parse_line).collect();
    published.sort_by_key(|manifest| manifest.published_at);
    published
}

fn map_versions(
    commits: &BTreeMap<GameVersion, ForkCommit>,
    published: &[PublishedManifest],
) -> BTreeMap<GameVersion, DepotManifestId> {
    commits
        .iter()
        .filter_map(|(game_version, commit)| {
            let newer = published
                .partition_point(|manifest| manifest.published_at <= commit.first_committed_at);
            let manifest = published.get(newer.checked_sub(1)?)?;
            Some((*game_version, manifest.manifest_id))
        })
        .collect()
}

fn refused_range(refused: &[GameVersion]) -> String {
    if let (Some(first), Some(last)) = (refused.first(), refused.last()) {
        format!(" ({first} to {last})")
    } else {
        String::new()
    }
}

fn say(progress: &mut impl Write, line: &str) {
    let _ = writeln!(progress, "{line}");
}

fn parse_line(line: &str) -> Option<PublishedManifest> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let [day, month, year, dash, time, zone, ..] = words.as_slice() else {
        return None;
    };
    let manifest_id = words.last()?.parse().ok()?;
    if !(*dash == "–" || *dash == "-") || *zone != "UTC" {
        return None;
    }
    let month = MONTHS.iter().position(|name| name == month)?;
    let mut clock = time.split(':').map(str::parse::<i64>);
    let (Some(Ok(hour)), Some(Ok(minute)), Some(Ok(second)), None) =
        (clock.next(), clock.next(), clock.next(), clock.next())
    else {
        return None;
    };
    let days = days_from_civil(
        year.parse().ok()?,
        i64::try_from(month).ok()? + 1,
        day.parse().ok()?,
    );
    Some(PublishedManifest {
        published_at: days * SECONDS_PER_DAY + hour * 3600 + minute * 60 + second,
        manifest_id,
    })
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_from_march = (month + 9) % 12;
    let day_of_year = (153 * month_from_march + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}
