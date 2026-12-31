use std::collections::BTreeMap;
use std::num::NonZeroU32;

use soular_demo::entities::{Entities, EntityView};
use soular_demo::ids::{EntityHandle, SteamId};
use soular_schemas::{ValveString, ViewSet, with_view_set};

use crate::clock::ClockState;
use crate::hero_states::HeroObservation;
use crate::{
    AnalysisError, EntityIndex, GameVersion, Health, HeroFrame, HeroId, HeroLife, LobbyPlayerSlot,
    MatchId, MatchTeam, PawnState, Player, PlayerTotals, RosterPlayer, Team,
};

use super::LIFE_ALIVE;
use crate::world::lane_from_index;

const NO_HERO: HeroId = HeroId(0);
const DISCONNECTED: u32 = soular_types::type_set_constant!(PlayerConnectedState::Disconnected);
const GOLD: usize = soular_types::type_set_constant!(ECurrencyType::EGold) as usize;

pub(crate) type ResolvePlayer = fn(&Entities, EntityIndex) -> Option<Player>;

pub(super) struct Projection {
    pub(super) game_rules: fn(EntityView<'_>) -> Option<GameRules>,
    pub(super) clock: fn(EntityView<'_>) -> Option<ClockState>,
    pub(super) melee: MeleeProjection,
    pub(super) resolve_player: ResolvePlayer,
    pub(super) controller:
        for<'entity> fn(EntityView<'entity>) -> Option<ControllerReading<'entity>>,
    pub(super) steam_id: fn(EntityView<'_>) -> Option<SteamId>,
    pub(super) pawn_net_worth: fn(EntityView<'_>) -> Option<i32>,
    pub(super) hero_state: fn(EntityView<'_>, &Entities) -> Option<HeroObservation>,
}

impl Projection {
    pub(super) fn new(game_version: GameVersion) -> Result<Self, AnalysisError> {
        let view_set = ViewSet::from_game_version(game_version)
            .ok_or(AnalysisError::MissingViewSet { game_version })?;
        Ok(with_view_set!(view_set, views => Self {
            game_rules: |entity| {
                let rules = views::CCitadelGameRulesProxy::from_entity(entity)?.m_pGameRules()?;
                Some(GameRules {
                    state: rules.m_eGameState().0,
                    mode: rules.m_eGameMode().0,
                    match_id: MatchId(rules.m_unMatchID().0),
                })
            },
            clock: |entity| {
                let rules = views::CCitadelGameRulesProxy::from_entity(entity)?.m_pGameRules()?;
                let paused_at = if rules.m_bGamePaused() {
                    Some(u32::try_from(rules.m_nPauseStartTick()).ok()?)
                } else {
                    None
                };
                Some(ClockState {
                    game_start_seconds: rules.m_flGameStartTime().0,
                    completed_pause_ticks: rules.m_nTotalPausedTicks(),
                    paused_at,
                })
            },
            melee: melee_projection(view_set),
            resolve_player: |entities, index| {
                let entity = entities.get(index)?;
                let controller = if let Some(controller) = views::CCitadelPlayerController::from_entity(entity) {
                    controller
                } else {
                    views::CCitadelPlayerPawn::from_entity(entity)?.m_hDefaultController()
                        .resolve(entities)?.narrow::<views::CCitadelPlayerController>()?
                };
                player(controller.m_unLobbyPlayerSlot().0, controller.m_iTeamNum())
            },
            steam_id: |entity| {
                let controller = views::CCitadelPlayerController::from_entity(entity)?;
                individual_account(SteamId(controller.m_steamID()))
            },
            controller: |entity| {
                let controller = views::CCitadelPlayerController::from_entity(entity)?;
                let data = controller.m_PlayerDataGlobal();
                let hero_id = HeroId(data.m_nHeroID().0);
                Some(ControllerReading {
                    player: player(controller.m_unLobbyPlayerSlot().0, controller.m_iTeamNum())?,
                    credit: Credit {
                        kills: data.m_iPlayerKills(),
                        assists: data.m_iPlayerAssists(),
                    },
                    totals: PlayerTotals {
                        hero_damage: u32::try_from(data.m_iHeroDamage()).ok(),
                        hero_healing: u32::try_from(data.m_iHeroHealing()).ok(),
                        objective_damage: u32::try_from(data.m_iObjectiveDamage()).ok(),
                        last_hits: u32::try_from(data.m_iLastHits()).ok(),
                    },
                    net_worth: data.m_iGoldNetWorth(),
                    is_disconnected: controller.m_iConnected().0 == DISCONNECTED,
                    hero_pawn: controller.m_hHeroPawn().handle,
                    hero_id: (hero_id != NO_HERO).then_some(hero_id),
                    name: controller.m_iszPlayerName(),
                })
            },
            pawn_net_worth: |entity| {
                let pawn = views::CCitadelPlayerPawn::from_entity(entity)?;
                pawn.m_nCurrencies().get(GOLD)?.checked_add(pawn.m_nSpentCurrencies().get(GOLD)?)
            },
            hero_state: |entity, entities| {
                let controller = views::CCitadelPlayerController::from_entity(entity)?;
                let player = player(controller.m_unLobbyPlayerSlot().0, controller.m_iTeamNum())?;
                let lane = controller.m_nOriginalLaneAssignment();
                let pawn = entities.entity_by_handle(controller.m_hHeroPawn().handle)
                    .filter(EntityView::is_visible)
                    .and_then(views::CCitadelPlayerPawn::from_entity);
                let data = controller.m_PlayerDataGlobal();
                let maximum = u32::try_from(data.m_iHealthMax()).ok().and_then(NonZeroU32::new);
                let health = |current: i32| Health {
                    current: current.max(0).cast_unsigned(),
                    maximum,
                };
                let pawn = pawn.map(|pawn| PawnState {
                    health: health(pawn.m_iHealth()),
                    is_alive: u32::from(pawn.m_lifeState()) == LIFE_ALIVE,
                });
                let life = if data.m_bAlive() {
                    HeroLife::Alive
                } else {
                    HeroLife::dead(data.m_flRespawnTime().0)
                };
                Some(HeroObservation {
                    slot: player.lobby_player_slot,
                    lane: lane_from_index(lane),
                    frame: HeroFrame {
                        pawn,
                        life,
                        kill_streak: data.m_iKillStreak(),
                        spectator_health: health(data.m_iHealth()),
                    },
                })
            },
        }))
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Credit {
    pub(super) kills: i32,
    pub(super) assists: i32,
}

pub(super) struct GameRules {
    pub(super) state: u32,
    pub(super) mode: u32,
    pub(super) match_id: MatchId,
}

pub(super) struct ControllerReading<'entity> {
    pub(super) player: Player,
    pub(super) credit: Credit,
    pub(super) totals: PlayerTotals,
    pub(super) net_worth: i32,
    pub(super) is_disconnected: bool,
    pub(super) hero_pawn: EntityHandle,
    hero_id: Option<HeroId>,
    name: ValveString<'entity>,
}

impl ControllerReading<'_> {
    pub(super) fn apply<'a>(
        &self,
        roster: &'a mut BTreeMap<LobbyPlayerSlot, RosterPlayer>,
    ) -> &'a RosterPlayer {
        let row = roster
            .entry(self.player.lobby_player_slot)
            .or_insert(RosterPlayer {
                player: self.player,
                hero_id: self.hero_id,
                display_name: None,
            });
        row.player = self.player;
        row.hero_id = self.hero_id;
        if row
            .display_name
            .as_ref()
            .is_some_and(|name| name.as_bytes() == self.name.0)
        {
            return row;
        }
        let name = String::from_utf8_lossy(self.name.0)
            .chars()
            .filter(|character| !character.is_control())
            .collect::<String>();
        let name = name.trim();
        if !name.is_empty() && row.display_name.as_deref() != Some(name) {
            row.display_name = Some(name.to_owned());
        }
        row
    }
}

type MeleeProjection = fn(&Entities, EntityIndex) -> Option<(EntityIndex, u32)>;

pub(crate) fn player(slot: u8, team: u8) -> Option<Player> {
    Some(Player {
        lobby_player_slot: LobbyPlayerSlot(u32::from(slot)),
        team: MatchTeam::from_team(Team(u32::from(team)))?,
    })
}

fn individual_account(id: SteamId) -> Option<SteamId> {
    const PUBLIC_INDIVIDUAL_DESKTOP: u64 = 0x0110_0001;
    (id.0 >> u32::BITS == PUBLIC_INDIVIDUAL_DESKTOP && id.account_id().0 != 0).then_some(id)
}

fn melee_projection(view_set: ViewSet) -> MeleeProjection {
    with_view_set!(view_set, views => |entities, index| {
        let pawn = views::CCitadelPlayerPawn::from_entity(entities.get(index)?)?;
        pawn.m_CCitadelAbilityComponent().m_vecAbilities().iter().find_map(|handle| {
            let entity = entities.entity_by_handle(handle.handle)?;
            let melee = views::CCitadel_Ability_HoldMelee::from_entity(entity)?;
            Some((entity.entity_index(), melee.m_eCurrentAttackType().0))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_player_identity_needs_a_public_individual_account_with_a_nonzero_number() {
        assert!(individual_account(SteamId(0)).is_none());
        assert!(individual_account(SteamId(1)).is_none());
        let prefix = 0x0110_0001_u64 << u32::BITS;
        assert!(individual_account(SteamId(prefix)).is_none());
        assert!(individual_account(SteamId(prefix + 1)).is_some());
    }

    #[test]
    fn a_display_name_loses_its_control_characters_and_its_outer_whitespace() {
        let player = Player {
            lobby_player_slot: LobbyPlayerSlot(1),
            team: MatchTeam::Amber,
        };
        let reading = |name| ControllerReading {
            player,
            credit: Credit::default(),
            totals: PlayerTotals {
                hero_damage: None,
                hero_healing: None,
                objective_damage: None,
                last_hits: None,
            },
            net_worth: 0,
            is_disconnected: false,
            hero_pawn: EntityHandle(0),
            hero_id: None,
            name: ValveString(name),
        };
        let mut roster = BTreeMap::new();
        reading(b" \x07Ab\x1bc\td \x00".as_slice()).apply(&mut roster);
        assert_eq!(
            roster[&player.lobby_player_slot].display_name.as_deref(),
            Some("Abcd")
        );
        reading(b"\x01 \x02".as_slice()).apply(&mut roster);
        assert_eq!(
            roster[&player.lobby_player_slot].display_name.as_deref(),
            Some("Abcd")
        );
    }
}
