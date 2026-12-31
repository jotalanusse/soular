mod collector;
mod match_start;
mod melee;
mod messages;
mod modifiers;
mod projection;

use std::io::{Read, Seek};
use std::ops::ControlFlow;
use std::sync::Arc;

use soular_demo::Demo;
use soular_demo::entities::{ClassFilter, EntityOptions, EntityReader};
use soular_demo::frames::FrameReader;
use soular_demo::ids::Tick;
use soular_demo::messages::MessageHeader;
use soular_demo::protos::PACKET_ENTITIES_MESSAGE_ID;
use soular_schemas::Family;
use soular_schemas::shared::family;

use crate::cooldowns::{ABILITY_SLOT, COOLDOWN_END};
use crate::replay::ReplayFeature;
use crate::spatial::SpatialCollector;
use crate::world::WorldCollector;
use crate::{
    AnalysisError, GameTick, GameVersion, MatchBounds, MatchId, ReplayAnalysis, ReplayPlan,
    ScanProgress, ScanStatistics,
};

use collector::{ClassIds, Collector};
use match_start::StartReader;
use messages::Messages;
use projection::Projection;

pub use match_start::MatchStart;
pub(crate) use projection::{ResolvePlayer, player};

pub(super) const RULES_CLASS: &str = family::CCitadelGameRulesProxy::NAME;
pub(super) const CONTROLLER_CLASS: &str = family::CCitadelPlayerController::NAME;
pub(super) const PAWN_CLASS: &str = family::CCitadelPlayerPawn::NAME;
const MELEE_CLASS: &str = family::CCitadel_Ability_HoldMelee::NAME;
pub(super) const BOSS_CLASS: &str = family::CNPC_MidBoss::NAME;
pub(super) const STRUCTURE_CLASSES: [&str; 5] = [
    family::CNPC_TrooperBoss::NAME,
    family::CNPC_Boss_Tier2::NAME,
    family::CNPC_BarrackBoss::NAME,
    family::CCitadel_Destroyable_Building::NAME,
    family::CNPC_Boss_Tier3::NAME,
];
pub(super) const LIFE_ALIVE: u32 = soular_types::type_set_constant!(LifeState_t::LIFE_ALIVE);
const PROGRESS_INTERVAL_BYTES: u64 = 1 << 20;

struct EntitySources {
    projection: Projection,
    classes: Option<ClassIds>,
    spatial: Option<SpatialCollector>,
    world: Option<WorldCollector>,
}

impl EntitySources {
    fn new(game_version: GameVersion, plan: &ReplayPlan) -> Result<Self, AnalysisError> {
        Ok(Self {
            projection: Projection::new(game_version)?,
            classes: None,
            spatial: plan
                .spatial
                .map(|detail| SpatialCollector::new(game_version, detail))
                .transpose()?,
            world: world_collector(game_version, plan)?,
        })
    }

    fn collect(
        &mut self,
        tick: GameTick,
        reader: &EntityReader<impl Read>,
        plan: &ReplayPlan,
        collector: &mut Collector,
    ) -> Result<(), AnalysisError> {
        let Some(entities) = reader.entities() else {
            return Ok(());
        };
        let classes = match &mut self.classes {
            Some(ids) if Arc::ptr_eq(&ids.schema, entities.schema()) => ids,
            Some(_) => return Err(AnalysisError::SchemaChanged { tick }),
            None => self.classes.insert(collector.bind(
                entities.schema(),
                plan,
                reader.message_reader().game_version(),
            )?),
        };
        collector.collect_entities(tick, reader, entities, classes, &self.projection)?;
        if let Some(spatial) = &mut self.spatial {
            spatial.collect(tick, entities)?;
        }
        if collector.first_tick.is_some()
            && let Some(world) = &mut self.world
        {
            world.collect(tick, entities)?;
        }
        Ok(())
    }
}

pub(crate) fn read(input: impl Read, plan: &ReplayPlan) -> Result<ReplayAnalysis, AnalysisError> {
    let collector = Collector::new(plan);
    let classes = collector.classes(plan);
    let reader = EntityReader::with_options(
        FrameReader::new(input).map_err(soular_demo::DemoError::from)?,
        options(&classes, plan),
    )?;
    scan(reader, collector, classes.len(), plan, |_| {
        ControlFlow::Continue(())
    })
}

pub(crate) fn analyze_demo(
    demo: Demo<impl Read + Seek>,
    plan: &ReplayPlan,
    progress: impl FnMut(ScanProgress) -> ControlFlow<()>,
) -> Result<ReplayAnalysis, AnalysisError> {
    let collector = Collector::new(plan);
    let classes = collector.classes(plan);
    let reader = demo.into_entity_reader(options(&classes, plan));
    scan(reader, collector, classes.len(), plan, progress)
}

fn options(classes: &[&str], plan: &ReplayPlan) -> EntityOptions {
    EntityOptions {
        classes: if plan.features.contains(&ReplayFeature::AbilityCooldowns) {
            ClassFilter::names_or_fields(classes.iter().copied(), [ABILITY_SLOT, COOLDOWN_END])
        } else {
            ClassFilter::only(classes.iter().copied())
        },
        ..Default::default()
    }
}

fn scan(
    mut reader: EntityReader<impl Read>,
    mut collector: Collector,
    entity_class_count: usize,
    plan: &ReplayPlan,
    mut progress: impl FnMut(ScanProgress) -> ControlFlow<()>,
) -> Result<ReplayAnalysis, AnalysisError> {
    let mut sources = EntitySources::new(reader.message_reader().game_version(), plan)?;
    let proto_set = reader.message_reader().proto_set();
    let messages = Messages::new(proto_set, &collector, plan)?;
    let mut start = StartReader::for_plan(plan, reader.message_reader())?;
    let mut statistics = ScanStatistics {
        entity_class_count,
        ..Default::default()
    };
    let mut last_tick = GameTick(0);
    let mut bounds: Option<MatchBounds> = None;
    let mut next_progress_bytes = 0;
    let mut melee = collector.tracks_melee().then(melee::Contacts::default);
    let tracks_parries = collector.tracks_parries();
    let tracks_modifiers = collector.tracks_modifiers();
    while let Some(header) = next_header(
        &mut reader,
        last_tick,
        melee.as_mut(),
        &sources.projection,
        &mut collector,
    )? {
        report_progress(
            &mut progress,
            reader.frame_reader().offset_bytes(),
            &mut next_progress_bytes,
            collector.match_id,
        )?;
        statistics.message_header_count += 1;
        let Tick::Game(tick) = header.tick else {
            continue;
        };
        advance_tick(tick, &mut last_tick)?;
        if bounds.is_some()
            && let Some(start) = &mut start
        {
            start.observe(header, &mut reader, &mut statistics)?;
        }
        if let Some(bounds) = bounds.filter(|bounds| tick > bounds.victory_tick) {
            let publishing = collector.collect_published_counters(
                &sources.projection,
                sources.classes.as_ref(),
                bounds,
                &reader,
                tick,
            );
            if !publishing {
                break;
            }
            continue;
        }
        if tracks_modifiers && collector.first_tick.is_some() && !reader.row_changes().is_empty() {
            collector.collect_modifiers(
                tick,
                &reader,
                &sources.projection,
                melee.as_mut().filter(|_| tracks_parries),
            )?;
        }
        if header.message_id == PACKET_ENTITIES_MESSAGE_ID {
            sources.collect(tick, &reader, plan, &mut collector)?;
        } else if collector.first_tick.is_some()
            && messages.damage.contains(&header.message_id)
            && let Some(melee) = &mut melee
        {
            statistics.decoded_message_count += 1;
            melee.damage(proto_set, header.tick, reader.read_body()?)?;
        } else if messages.victory.ids.contains(&header.message_id) {
            statistics.decoded_message_count += 1;
            bounds = bounds.or(messages.read_victory(header, tick, &mut reader, &collector)?);
        } else if collector.first_tick.is_some()
            && messages.collect_live(
                header,
                &mut reader,
                sources.projection.resolve_player,
                &mut collector,
                sources.world.as_mut(),
            )?
        {
            statistics.decoded_message_count += 1;
        }
    }
    let bounds = bounds.ok_or_else(|| AnalysisError::MissingVictory {
        end: reader.frame_reader().end(),
    })?;
    let mut replay =
        collector.finish(&reader, bounds, statistics, sources.spatial, sources.world)?;
    if let Some(start) = start {
        let match_id = replay.match_id();
        replay.parts.start_time = start
            .read_remaining(
                reader.into_message_reader(),
                &mut replay.parts.scan_statistics,
                |offset| report_progress(&mut progress, offset, &mut next_progress_bytes, match_id),
            )?
            .and_then(|metadata| metadata.for_match(match_id));
    }
    Ok(replay)
}

fn next_header(
    reader: &mut EntityReader<impl Read>,
    tick: GameTick,
    melee: Option<&mut melee::Contacts>,
    projection: &Projection,
    collector: &mut Collector,
) -> Result<Option<MessageHeader>, AnalysisError> {
    if let Some(contacts) = melee
        && !contacts.is_empty()
    {
        if let Some(header) = reader.next_header_up_to(Tick::Game(tick))? {
            return Ok(Some(header));
        }
        contacts.publish(tick, reader.entities(), projection, collector);
    }
    Ok(reader.next_header()?)
}

fn advance_tick(tick: GameTick, last_tick: &mut GameTick) -> Result<(), AnalysisError> {
    if tick < *last_tick {
        return Err(AnalysisError::TickRegression {
            last_tick: *last_tick,
            tick,
        });
    }
    *last_tick = tick;
    Ok(())
}

fn world_collector(
    game_version: GameVersion,
    plan: &ReplayPlan,
) -> Result<Option<WorldCollector>, AnalysisError> {
    plan.bridge_buff_sites
        .as_deref()
        .map(|sites| WorldCollector::new(game_version, sites))
        .transpose()
}

fn report_progress(
    progress: &mut impl FnMut(ScanProgress) -> ControlFlow<()>,
    offset_bytes: u64,
    next_progress_bytes: &mut u64,
    match_id: Option<MatchId>,
) -> Result<(), AnalysisError> {
    if offset_bytes >= *next_progress_bytes {
        if progress(ScanProgress {
            input_offset_bytes: offset_bytes,
            match_id,
        })
        .is_break()
        {
            return Err(AnalysisError::Canceled);
        }
        *next_progress_bytes = offset_bytes.saturating_add(PROGRESS_INTERVAL_BYTES);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tick_before_the_last_one_fails_the_scan() {
        let mut last_tick = GameTick(5);
        assert!(matches!(
            advance_tick(GameTick(4), &mut last_tick),
            Err(AnalysisError::TickRegression {
                last_tick: GameTick(5),
                tick: GameTick(4)
            })
        ));
    }
}
