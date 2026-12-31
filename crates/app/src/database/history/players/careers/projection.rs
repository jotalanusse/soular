use std::collections::{HashMap, HashSet};

use diesel::connection::DefaultLoadingMode;
use diesel::sql_types::{BigInt, Bool, Nullable, Text};
use diesel::{QueryableByName, RunQueryDsl as _, SqliteConnection, sql_query};
use soular_analysis::HeroId;
use soular_ids::SteamId;

use super::{Career, Directory, RecordedName};
use crate::database::history::{
    matches::hero_id,
    players::{FINAL_SAMPLES, add_reading},
};
use crate::database::{DatabaseError, Result, timing};
use crate::library::records::SavedPlayer;

#[derive(QueryableByName)]
struct AppearanceRow {
    #[diesel(sql_type = Text)]
    player_id: String,
    #[diesel(sql_type = Text)]
    steam_id: String,
    #[diesel(sql_type = Text)]
    match_player_id: String,
    #[diesel(sql_type = Nullable<Text>)]
    name: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    hero_id: Option<i64>,
    #[diesel(sql_type = Nullable<Bool>)]
    won: Option<bool>,
    #[diesel(sql_type = Nullable<BigInt>)]
    kills: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    deaths: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    assists: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    hero_damage: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    hero_healing: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    net_worth: Option<i64>,
}

impl Directory {
    pub(in crate::database::history) fn projection() -> String {
        format!(
            "SELECT a.player_id, p.steam_id, a.match_player_id, a.hero_id, n.name,
                    a.winner = a.team AS won,
                    s.kills, s.deaths, s.assists, s.hero_damage, s.hero_healing, s.net_worth
             FROM player_appearances a JOIN players p ON p.id = a.player_id
             {FINAL_SAMPLES}
             LEFT JOIN player_names n ON n.match_player_id = a.match_player_id AND n.deleted_at IS NULL
             WHERE a.profile_id = ?
             ORDER BY a.player_id, a.started_at DESC NULLS LAST, a.match_id, n.tick DESC"
        )
    }

    pub(in crate::database::history::players) fn load(
        connection: &mut SqliteConnection,
        profile: &str,
    ) -> Result<Self> {
        let rows = sql_query(Self::projection())
            .bind::<Text, _>(profile)
            .load_iter::<AppearanceRow, DefaultLoadingMode>(timing::named(
                connection,
                "directory_rebuild",
            ))?;
        let mut careers = HashMap::new();
        let mut current: Option<CareerBuilder> = None;
        for row in rows {
            let row = row?;
            if current
                .as_ref()
                .is_none_or(|builder| builder.player.id != row.player_id)
            {
                if let Some(previous) = current.take() {
                    previous.finish(&mut careers);
                }
                current = Some(CareerBuilder::new(&row)?);
            }
            current
                .as_mut()
                .ok_or(DatabaseError::InvalidData)?
                .add(row)?;
        }
        if let Some(last) = current {
            last.finish(&mut careers);
        }
        Ok(Self {
            profile: profile.to_owned(),
            careers,
        })
    }
}

struct CareerBuilder {
    player: SavedPlayer,
    last_appearance: String,
    names: Vec<RecordedName>,
    observed: HashSet<String>,
    heroes: Vec<(HeroId, u64)>,
}

impl CareerBuilder {
    fn new(row: &AppearanceRow) -> Result<Self> {
        Ok(Self {
            player: SavedPlayer {
                id: row.player_id.clone(),
                steam_id: SteamId(
                    row.steam_id
                        .parse()
                        .map_err(|_| DatabaseError::InvalidData)?,
                ),
                name: None,
                matched_name: None,
                hero_id: None,
                match_count: 0,
                wins: 0,
                losses: 0,
                kills: Some(0),
                deaths: Some(0),
                assists: Some(0),
                hero_damage: Some(0),
                hero_healing: Some(0),
                net_worth: Some(0),
            },
            last_appearance: String::new(),
            names: Vec::new(),
            observed: HashSet::new(),
            heroes: Vec::new(),
        })
    }

    fn add(&mut self, row: AppearanceRow) -> Result<()> {
        if let Some(name) = row.name
            && self.observed.insert(name.clone())
        {
            self.names.push(RecordedName {
                folded: name.to_lowercase(),
                name,
            });
        }
        if self.last_appearance == row.match_player_id {
            return Ok(());
        }
        self.last_appearance = row.match_player_id;
        if let Some(id) = hero_id(row.hero_id)? {
            if let Some((_, played)) = self.heroes.iter_mut().find(|(hero, _)| *hero == id) {
                *played += 1;
            } else {
                self.heroes.push((id, 1));
            }
        }
        let player = &mut self.player;
        player.match_count += 1;
        match row.won {
            Some(true) => player.wins += 1,
            Some(false) => player.losses += 1,
            None => {}
        }
        add_reading(&mut player.kills, row.kills)?;
        add_reading(&mut player.deaths, row.deaths)?;
        add_reading(&mut player.assists, row.assists)?;
        add_reading(&mut player.hero_damage, row.hero_damage)?;
        add_reading(&mut player.hero_healing, row.hero_healing)?;
        add_reading(&mut player.net_worth, row.net_worth)
    }

    fn finish(mut self, careers: &mut HashMap<String, Career>) {
        self.player.name = self.names.first().map(|entry| entry.name.clone());
        self.player.hero_id = self
            .heroes
            .into_iter()
            .rev()
            .max_by_key(|(_, games)| *games)
            .map(|(id, _)| id);
        careers.insert(
            self.player.id.clone(),
            Career {
                player: self.player,
                names: self.names,
            },
        );
    }
}
