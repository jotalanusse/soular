use std::collections::HashMap;

use diesel::connection::DefaultLoadingMode;
use diesel::sql_types::{BigInt, Integer, Nullable, Text};
use diesel::{QueryableByName, RunQueryDsl as _, SqliteConnection, sql_query};

use super::Directory;
use crate::database::history::matches::{hero_id, team};
use crate::database::{DatabaseError, Result, timing};
use crate::library::records::{Appearance, Outcomes, Partner, Peer, PlayerOutcome, SharedGame};

const PREVIEW_COUNT: usize = 5;

#[derive(QueryableByName)]
struct Meeting {
    #[diesel(sql_type = Text)]
    player_id: String,
    #[diesel(sql_type = Text)]
    match_id: String,
    #[diesel(sql_type = Integer)]
    team: i32,
    #[diesel(sql_type = Nullable<BigInt>)]
    hero_id: Option<i64>,
}

impl Outcomes {
    pub(super) fn record(&mut self, outcome: PlayerOutcome) {
        self.match_count += 1;
        match outcome {
            PlayerOutcome::Win => self.wins += 1,
            PlayerOutcome::Loss => self.losses += 1,
            PlayerOutcome::Unknown => {}
        }
    }
}

pub(super) fn peers(
    connection: &mut SqliteConnection,
    profile: &str,
    player: &str,
    directory: &Directory,
    appearances: &[Appearance],
) -> Result<Vec<Peer>> {
    let rows = sql_query(
        "SELECT a.player_id, a.match_id, a.team, a.hero_id
         FROM player_appearances a
         WHERE a.profile_id = ?1 AND a.player_id <> ?2 AND a.match_id IN (
             SELECT match_id FROM player_appearances WHERE profile_id = ?1 AND player_id = ?2)",
    )
    .bind::<Text, _>(profile)
    .bind::<Text, _>(player)
    .load_iter::<Meeting, DefaultLoadingMode>(timing::named(connection, "player_relationships"))?;
    let indices = appearances
        .iter()
        .enumerate()
        .map(|(index, game)| (game.game.id.as_str(), index))
        .collect::<HashMap<_, _>>();
    let mut games = HashMap::<String, Vec<SharedGame>>::new();
    for row in rows {
        let row = row?;
        let appearance = *indices
            .get(row.match_id.as_str())
            .ok_or(DatabaseError::InvalidData)?;
        games.entry(row.player_id).or_default().push(SharedGame {
            appearance,
            hero_id: hero_id(row.hero_id)?,
            is_teammate: team(row.team)? == appearances[appearance].score.team,
        });
    }
    let mut peers = Vec::with_capacity(games.len());
    for (id, mut meetings) in games {
        meetings.sort_unstable_by_key(|game| game.appearance);
        let identity = directory.player(&id)?;
        let mut with = Outcomes::default();
        let mut against = Outcomes::default();
        for game in &meetings {
            let record = if game.is_teammate {
                &mut with
            } else {
                &mut against
            };
            record.record(appearances[game.appearance].outcome);
        }
        let partner = Partner {
            id,
            name: identity.name.clone(),
            hero_id: identity.hero_id,
            position: 0,
            with,
            against,
        };
        peers.push(Peer {
            partner,
            games: meetings,
        });
    }
    peers.sort_unstable_by(|a, b| {
        b.games
            .len()
            .cmp(&a.games.len())
            .then_with(|| a.partner.id.cmp(&b.partner.id))
    });
    for (index, peer) in peers.iter_mut().enumerate() {
        peer.partner.position = index;
    }
    Ok(peers)
}

pub(super) fn leaders(peers: &[Peer], side: impl Fn(&Partner) -> Outcomes) -> Vec<Partner> {
    let mut leaders = peers
        .iter()
        .map(|peer| &peer.partner)
        .filter(|partner| side(partner).match_count > 0)
        .collect::<Vec<_>>();
    let rank = |a: &&Partner, b: &&Partner| {
        side(b)
            .match_count
            .cmp(&side(a).match_count)
            .then_with(|| a.id.cmp(&b.id))
    };
    if leaders.len() > PREVIEW_COUNT {
        leaders.select_nth_unstable_by(PREVIEW_COUNT, rank);
        leaders.truncate(PREVIEW_COUNT);
    }
    leaders.sort_unstable_by(rank);
    leaders.into_iter().cloned().collect()
}
