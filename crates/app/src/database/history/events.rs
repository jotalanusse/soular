#[cfg(test)]
mod tests;

use diesel::connection::DefaultLoadingMode;
use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::Text;
use soular_analysis::{BridgeBuffKind, GameTick, Lane, LobbyPlayerSlot};

use super::{matches::team, signed, unsigned};
use crate::database::{DatabaseError, Result, new_id, timing};
use crate::library::model::{MatchRecord, SavedEvent, SavedEventKind, StructureKind};

diesel::table! {
    match_events (id) {
        id -> Text,
        match_id -> Text,
        tick -> BigInt,
        ordinal -> BigInt,
        elapsed_ms -> BigInt,
        kind -> Text,
        owner_team -> Nullable<Integer>,
        lane -> Nullable<Integer>,
        bridge_buff -> Nullable<Text>,
        lobby_player_slot -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
        deleted_at -> Nullable<BigInt>,
    }
}

#[derive(Insertable, QueryableByName)]
#[diesel(table_name = match_events, treat_none_as_default_value = false)]
struct EventRow {
    tick: i64,
    elapsed_ms: i64,
    kind: String,
    owner_team: Option<i32>,
    lane: Option<i32>,
    bridge_buff: Option<String>,
    lobby_player_slot: Option<i64>,
}

impl TryFrom<&SavedEvent> for EventRow {
    type Error = DatabaseError;

    fn try_from(event: &SavedEvent) -> Result<Self> {
        let mut row = Self {
            tick: i64::from(event.tick.0),
            elapsed_ms: signed(event.elapsed_ms)?,
            kind: String::new(),
            owner_team: None,
            lane: None,
            bridge_buff: None,
            lobby_player_slot: None,
        };
        let kind = match &event.kind {
            SavedEventKind::Structure { owner, kind, lane } => {
                row.owner_team =
                    Some(i32::try_from(owner.team().0).map_err(|_| DatabaseError::InvalidData)?);
                row.lane = lane.map(|lane| i32::from(lane.0));
                match kind {
                    StructureKind::Guardian => "guardian",
                    StructureKind::Walker => "walker",
                    StructureKind::Shrine => "shrine",
                    StructureKind::BaseGuardian => "base_guardian",
                    StructureKind::PatronPhaseOne => "patron_phase_one",
                    StructureKind::PatronPhaseTwo => "patron_phase_two",
                }
            }
            SavedEventKind::MidBossArrived => "mid_boss_arrived",
            SavedEventKind::BridgeBuffArrived(buff) => {
                row.bridge_buff = Some(buff_name(*buff).to_owned());
                "bridge_buff_arrived"
            }
            SavedEventKind::BridgeBuffCollected { buff, slot } => {
                row.bridge_buff = Some(buff_name(*buff).to_owned());
                row.lobby_player_slot = Some(i64::from(slot.0));
                "bridge_buff_collected"
            }
            SavedEventKind::RejuvenatorDescending => "rejuvenator_descending",
            SavedEventKind::RiftOpened => "rift_opened",
        };
        kind.clone_into(&mut row.kind);
        Ok(row)
    }
}

impl TryFrom<EventRow> for SavedEvent {
    type Error = DatabaseError;

    fn try_from(row: EventRow) -> Result<Self> {
        let kind = match row.kind.as_str() {
            "mid_boss_arrived" => SavedEventKind::MidBossArrived,
            "bridge_buff_arrived" => SavedEventKind::BridgeBuffArrived(buff_kind(&row)?),
            "bridge_buff_collected" => SavedEventKind::BridgeBuffCollected {
                buff: buff_kind(&row)?,
                slot: LobbyPlayerSlot(
                    u32::try_from(row.lobby_player_slot.ok_or(DatabaseError::InvalidData)?)
                        .map_err(|_| DatabaseError::InvalidData)?,
                ),
            },
            "rejuvenator_descending" => SavedEventKind::RejuvenatorDescending,
            "rift_opened" => SavedEventKind::RiftOpened,
            structure => SavedEventKind::Structure {
                owner: team(row.owner_team.ok_or(DatabaseError::InvalidData)?)?,
                kind: match structure {
                    "guardian" => StructureKind::Guardian,
                    "walker" => StructureKind::Walker,
                    "shrine" => StructureKind::Shrine,
                    "base_guardian" => StructureKind::BaseGuardian,
                    "patron_phase_one" => StructureKind::PatronPhaseOne,
                    "patron_phase_two" => StructureKind::PatronPhaseTwo,
                    _ => return Err(DatabaseError::InvalidData),
                },
                lane: row
                    .lane
                    .map(i16::try_from)
                    .transpose()
                    .map_err(|_| DatabaseError::InvalidData)?
                    .map(Lane),
            },
        };
        Ok(Self {
            tick: GameTick(u32::try_from(row.tick).map_err(|_| DatabaseError::InvalidData)?),
            elapsed_ms: unsigned(row.elapsed_ms)?,
            kind,
        })
    }
}

pub(super) fn replace(
    db: &mut SqliteConnection,
    match_id: &str,
    record: &MatchRecord,
    saved_at: i64,
) -> Result<()> {
    use match_events as events;

    diesel::delete(events::table.filter(events::match_id.eq(match_id)))
        .execute(timing::named(db, "clear_events"))?;
    for (ordinal, event) in record.events.iter().enumerate() {
        if !(record.first_tick..=record.victory_tick).contains(&event.tick)
            || event.elapsed_ms > record.duration_ms
        {
            return Err(DatabaseError::InvalidData);
        }
        let ordinal = i64::try_from(ordinal).map_err(|_| DatabaseError::InvalidData)?;
        diesel::insert_into(events::table)
            .values((
                events::id.eq(new_id()),
                events::match_id.eq(match_id),
                events::ordinal.eq(ordinal),
                EventRow::try_from(event)?,
                events::created_at.eq(saved_at),
                events::updated_at.eq(saved_at),
            ))
            .execute(timing::named(db, "insert_event"))?;
    }
    Ok(())
}

pub(super) fn load(
    db: &mut SqliteConnection,
    profile: &str,
    match_id: &str,
) -> Result<Vec<SavedEvent>> {
    let rows = sql_query(
        "SELECT e.tick, e.elapsed_ms, e.kind, e.owner_team, e.lane, e.bridge_buff, e.lobby_player_slot
         FROM match_events e
         JOIN matches m ON m.id = e.match_id AND m.deleted_at IS NULL
         JOIN profile_matches pm ON pm.match_id = m.id AND pm.deleted_at IS NULL
         JOIN profiles p ON p.id = pm.profile_id AND p.deleted_at IS NULL
         LEFT JOIN match_players mp ON mp.match_id = e.match_id AND mp.lobby_player_slot = e.lobby_player_slot AND mp.deleted_at IS NULL
         LEFT JOIN match_teams t ON t.match_id = e.match_id AND t.team = COALESCE(e.owner_team, mp.team) AND t.deleted_at IS NULL
         WHERE pm.profile_id = ? AND e.match_id = ? AND e.deleted_at IS NULL
           AND (t.id IS NOT NULL OR (e.owner_team IS NULL AND e.lobby_player_slot IS NULL))
         ORDER BY e.tick, e.ordinal",
    )
    .bind::<Text, _>(profile)
    .bind::<Text, _>(match_id)
    .load_iter::<EventRow, DefaultLoadingMode>(timing::named(db, "match_events"))?;
    rows.map(|row| SavedEvent::try_from(row?)).collect()
}

fn buff_name(buff: BridgeBuffKind) -> &'static str {
    match buff {
        BridgeBuffKind::Casting => "casting",
        BridgeBuffKind::Gun => "gun",
        BridgeBuffKind::Movement => "movement",
        BridgeBuffKind::Survival => "survival",
    }
}

fn buff_kind(row: &EventRow) -> Result<BridgeBuffKind> {
    match row.bridge_buff.as_deref() {
        Some("casting") => Ok(BridgeBuffKind::Casting),
        Some("gun") => Ok(BridgeBuffKind::Gun),
        Some("movement") => Ok(BridgeBuffKind::Movement),
        Some("survival") => Ok(BridgeBuffKind::Survival),
        _ => Err(DatabaseError::InvalidData),
    }
}
