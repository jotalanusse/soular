use diesel::sql_types::Text;
use diesel::{
    Insertable, Queryable, QueryableByName, RunQueryDsl as _, Selectable, SqliteConnection,
    insert_into, sql_query,
};
use uuid::Uuid;

use soular_analysis::WorldPosition;

use super::{signed, unsigned};
use crate::database::{DatabaseError, Result, timing};
use crate::library::model::{MatchRecord, PlayerRecord, PlayerValues, Sample, TeamRecord};

diesel::table! {
    player_samples (id) {
        id -> Binary,
        match_player_id -> Text,
        tick -> BigInt,
        elapsed_ms -> BigInt,
        is_final -> Bool,
        kills -> Nullable<BigInt>,
        deaths -> Nullable<BigInt>,
        assists -> Nullable<BigInt>,
        hero_damage -> Nullable<BigInt>,
        hero_healing -> Nullable<BigInt>,
        objective_damage -> Nullable<BigInt>,
        last_hits -> Nullable<BigInt>,
        net_worth -> Nullable<BigInt>,
        distance_mm -> Nullable<BigInt>,
        light_melee_hits -> Nullable<BigInt>,
        heavy_melee_hits -> Nullable<BigInt>,
        melee_parries -> Nullable<BigInt>,
        incoming_melee_attacks -> Nullable<BigInt>,
        times_parried -> Nullable<BigInt>,
        bag_souls -> Nullable<BigInt>,
        current_health -> Nullable<BigInt>,
        max_health -> Nullable<BigInt>,
        golden_statue_buffs -> Nullable<BigInt>,
        bridge_buffs -> Nullable<BigInt>,
        rejuvenators -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
        deleted_at -> Nullable<BigInt>,
        position_x_units -> Nullable<Float>,
        position_y_units -> Nullable<Float>,
        position_z_units -> Nullable<Float>,
        is_alive -> Nullable<Bool>,
    }
}

#[derive(Insertable, Queryable, QueryableByName, Selectable)]
#[diesel(table_name = player_samples, treat_none_as_default_value = false)]
pub(super) struct PlayerValuesRow {
    kills: Option<i64>,
    deaths: Option<i64>,
    assists: Option<i64>,
    hero_damage: Option<i64>,
    hero_healing: Option<i64>,
    objective_damage: Option<i64>,
    last_hits: Option<i64>,
    net_worth: Option<i64>,
    distance_mm: Option<i64>,
    light_melee_hits: Option<i64>,
    heavy_melee_hits: Option<i64>,
    melee_parries: Option<i64>,
    incoming_melee_attacks: Option<i64>,
    times_parried: Option<i64>,
    bag_souls: Option<i64>,
    current_health: Option<i64>,
    max_health: Option<i64>,
    golden_statue_buffs: Option<i64>,
    bridge_buffs: Option<i64>,
    rejuvenators: Option<i64>,
    position_x_units: Option<f32>,
    position_y_units: Option<f32>,
    position_z_units: Option<f32>,
    is_alive: Option<bool>,
}

impl TryFrom<PlayerValues> for PlayerValuesRow {
    type Error = DatabaseError;

    fn try_from(values: PlayerValues) -> Result<Self> {
        let position = values.position.map(checked_position).transpose()?;
        Ok(Self {
            kills: values.kills.map(signed).transpose()?,
            deaths: values.deaths.map(signed).transpose()?,
            assists: values.assists.map(signed).transpose()?,
            hero_damage: values.hero_damage.map(signed).transpose()?,
            hero_healing: values.hero_healing.map(signed).transpose()?,
            objective_damage: values.objective_damage.map(signed).transpose()?,
            last_hits: values.last_hits.map(signed).transpose()?,
            net_worth: values.net_worth.map(signed).transpose()?,
            distance_mm: values.distance_mm.map(signed).transpose()?,
            light_melee_hits: values.light_melee_hits.map(signed).transpose()?,
            heavy_melee_hits: values.heavy_melee_hits.map(signed).transpose()?,
            melee_parries: values.melee_parries.map(signed).transpose()?,
            incoming_melee_attacks: values.incoming_melee_attacks.map(signed).transpose()?,
            times_parried: values.times_parried.map(signed).transpose()?,
            bag_souls: values.bag_souls.map(signed).transpose()?,
            current_health: values.current_health.map(signed).transpose()?,
            max_health: values.max_health.map(signed).transpose()?,
            golden_statue_buffs: values.golden_statue_buffs.map(signed).transpose()?,
            bridge_buffs: values.bridge_buffs.map(signed).transpose()?,
            rejuvenators: values.rejuvenators.map(signed).transpose()?,
            position_x_units: position.map(|point| point.x_units),
            position_y_units: position.map(|point| point.y_units),
            position_z_units: position.map(|point| point.z_units),
            is_alive: values.is_alive,
        })
    }
}

impl TryFrom<PlayerValuesRow> for PlayerValues {
    type Error = DatabaseError;

    fn try_from(row: PlayerValuesRow) -> Result<Self> {
        let position = match (
            row.position_x_units,
            row.position_y_units,
            row.position_z_units,
        ) {
            (None, None, None) => None,
            (Some(x_units), Some(y_units), Some(z_units)) => {
                Some(checked_position(WorldPosition {
                    x_units,
                    y_units,
                    z_units,
                })?)
            }
            _ => return Err(DatabaseError::InvalidData),
        };
        Ok(Self {
            kills: row.kills.map(unsigned).transpose()?,
            deaths: row.deaths.map(unsigned).transpose()?,
            assists: row.assists.map(unsigned).transpose()?,
            hero_damage: row.hero_damage.map(unsigned).transpose()?,
            hero_healing: row.hero_healing.map(unsigned).transpose()?,
            objective_damage: row.objective_damage.map(unsigned).transpose()?,
            last_hits: row.last_hits.map(unsigned).transpose()?,
            net_worth: row.net_worth.map(unsigned).transpose()?,
            distance_mm: row.distance_mm.map(unsigned).transpose()?,
            light_melee_hits: row.light_melee_hits.map(unsigned).transpose()?,
            heavy_melee_hits: row.heavy_melee_hits.map(unsigned).transpose()?,
            melee_parries: row.melee_parries.map(unsigned).transpose()?,
            incoming_melee_attacks: row.incoming_melee_attacks.map(unsigned).transpose()?,
            times_parried: row.times_parried.map(unsigned).transpose()?,
            bag_souls: row.bag_souls.map(unsigned).transpose()?,
            current_health: row.current_health.map(unsigned).transpose()?,
            max_health: row.max_health.map(unsigned).transpose()?,
            golden_statue_buffs: row.golden_statue_buffs.map(unsigned).transpose()?,
            bridge_buffs: row.bridge_buffs.map(unsigned).transpose()?,
            rejuvenators: row.rejuvenators.map(unsigned).transpose()?,
            position,
            is_alive: row.is_alive,
        })
    }
}

#[derive(Insertable)]
#[diesel(table_name = player_samples, treat_none_as_default_value = false)]
struct PlayerSample<'a> {
    id: &'a [u8],
    match_player_id: &'a str,
    tick: i64,
    elapsed_ms: i64,
    is_final: bool,
    #[diesel(embed)]
    values: PlayerValuesRow,
    created_at: i64,
    updated_at: i64,
}

diesel::table! {
    team_samples (id) {
        id -> Binary,
        match_team_id -> Text,
        tick -> BigInt,
        elapsed_ms -> BigInt,
        is_final -> Bool,
        rifts_won -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
        deleted_at -> Nullable<BigInt>,
    }
}

#[derive(Insertable)]
#[diesel(table_name = team_samples, treat_none_as_default_value = false)]
struct TeamSample<'a> {
    id: &'a [u8],
    match_team_id: &'a str,
    tick: i64,
    elapsed_ms: i64,
    is_final: bool,
    rifts_won: Option<i64>,
    created_at: i64,
    updated_at: i64,
}

pub(super) fn player(
    connection: &mut SqliteConnection,
    match_player_id: &str,
    player: &PlayerRecord,
    record: &MatchRecord,
    opened_at: i64,
) -> Result<()> {
    sql_query("DELETE FROM player_samples WHERE match_player_id = ?")
        .bind::<Text, _>(match_player_id)
        .execute(timing::named(connection, "clear_player_samples"))?;
    let final_sample = Sample {
        tick: record.victory_tick,
        elapsed_ms: record.duration_ms,
        values: player.values,
    };
    for sample in player.samples.iter().chain([&final_sample]) {
        if sample.tick > record.victory_tick || sample.elapsed_ms > record.duration_ms {
            return Err(DatabaseError::InvalidData);
        }
        let id = Uuid::now_v7();
        let row = PlayerSample {
            id: id.as_bytes(),
            match_player_id,
            tick: i64::from(sample.tick.0),
            elapsed_ms: signed(sample.elapsed_ms)?,
            is_final: sample.tick == record.victory_tick,
            values: sample.values.try_into()?,
            created_at: opened_at,
            updated_at: opened_at,
        };
        insert_into(player_samples::table)
            .values(row)
            .execute(timing::named(connection, "insert_player_sample"))?;
    }
    Ok(())
}

pub(super) fn team(
    connection: &mut SqliteConnection,
    match_team_id: &str,
    team: &TeamRecord,
    record: &MatchRecord,
    opened_at: i64,
) -> Result<()> {
    sql_query("DELETE FROM team_samples WHERE match_team_id = ?")
        .bind::<Text, _>(match_team_id)
        .execute(timing::named(connection, "clear_team_samples"))?;
    let final_sample = Sample {
        tick: record.victory_tick,
        elapsed_ms: record.duration_ms,
        values: team.values,
    };
    for sample in team.samples.iter().chain([&final_sample]) {
        if sample.tick > record.victory_tick || sample.elapsed_ms > record.duration_ms {
            return Err(DatabaseError::InvalidData);
        }
        let id = Uuid::now_v7();
        let values = &sample.values;
        let row = TeamSample {
            id: id.as_bytes(),
            match_team_id,
            tick: i64::from(sample.tick.0),
            elapsed_ms: signed(sample.elapsed_ms)?,
            is_final: sample.tick == record.victory_tick,
            rifts_won: values.rifts_won.map(signed).transpose()?,
            created_at: opened_at,
            updated_at: opened_at,
        };
        insert_into(team_samples::table)
            .values(row)
            .execute(timing::named(connection, "insert_team_sample"))?;
    }
    Ok(())
}

fn checked_position(position: WorldPosition) -> Result<WorldPosition> {
    if position.x_units.is_finite() && position.y_units.is_finite() && position.z_units.is_finite()
    {
        Ok(position)
    } else {
        Err(DatabaseError::InvalidData)
    }
}
