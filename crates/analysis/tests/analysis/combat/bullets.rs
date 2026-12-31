use std::path::Path;

use soular_analysis::{MatchId, PlayerMetric, ReplayPlan};
use soular_corpus::Corpus;
use soular_demo::Demo;
use soular_demo::entities::{ClassFilter, Entities, EntityOptions};
use soular_demo::events::MessageSelection;
use soular_demo::ids::{EntityIndex, Tick};
use soular_demo::protos::{decode, with_proto_set};
use soular_schemas::{ViewSet, with_view_set};
use soular_test_support::TestResult;

const BULLET: u32 = soular_types::type_set_constant!(ECitadelDamageType::CITADEL_DAMAGETYPE_BULLET);
const HEADSHOT: u32 = soular_types::type_set_constant!(DamageTypes_t::DMG_HEADSHOT);

#[test]
fn enemy_hero_damage_reports_can_undercount_or_overcount_individual_bullet_hits() -> TestResult {
    let corpus = Corpus::open_workspace()?;
    let slot = 9;
    for (id, reports, hits) in [
        (109_177_814, (181, 53), (181, 53)),
        (135_713_754, (357, 79), (1_831, 227)),
        (139_906_674, (214, 21), (182, 21)),
    ] {
        let Some(demo) = corpus.selected_demo(MatchId(id))? else {
            continue;
        };
        let observed = damage_reports(&demo.path, slot)?;
        assert_eq!(observed, reports, "damage reports in {id}");
        let reference = final_bullet_counts(&demo.path, slot)?;
        assert_eq!(reference, hits, "individual contacts in {id}");
    }
    Ok(())
}

fn damage_reports(path: &Path, slot: u8) -> TestResult<(u32, u32)> {
    let bounds = ReplayPlan::new([PlayerMetric::Deaths]).open(path)?.bounds();
    let demo = Demo::open(path)?;
    let views = ViewSet::from_game_version(demo.info().game_version).ok_or("no views")?;
    let protos = demo.info().proto_set;
    let player: fn(&Entities, EntityIndex) -> Option<(u8, u8)> = with_view_set!(views, views => |entities, index| {
        let pawn = views::CCitadelPlayerPawn::from_entity(entities.get(index)?)?;
        let owner = pawn.m_hDefaultController().resolve(entities)?.narrow::<views::CCitadelPlayerController>()?;
        let hero = entities.entity_by_handle(owner.m_hHeroPawn().handle)?;
        (hero.entity_index() == index).then(|| (owner.m_unLobbyPlayerSlot().0, owner.m_iTeamNum()))
    });
    let damage = MessageSelection::new(["CCitadelUserMessage_Damage"])?;
    let mut reader = demo.into_entity_reader(EntityOptions {
        classes: ClassFilter::only(["CCitadelPlayerController", "CCitadelPlayerPawn"]),
        ..Default::default()
    });
    let mut reports = 0;
    let mut flagged = 0;
    while let Some(header) = reader.next_header_up_to(Tick::Game(bounds.victory_tick))? {
        if !damage.contains(protos, header.message_id)
            || header
                .tick
                .game_tick()
                .is_none_or(|tick| tick < bounds.first_tick)
        {
            continue;
        }
        let body = reader.read_body()?;
        let (attacker, victim, flags) = with_proto_set!(protos, p => {
            let report = decode::<p::CCitadelUserMessageDamage>(body)?;
            if report.citadel_type.and_then(|v| u32::try_from(v).ok()) != Some(BULLET) {
                continue;
            }
            assert_eq!(report.hits, None, "pellet count at {:?}", header.tick);
            (report.entindex_attacker, report.entindex_victim, report.r#type.unwrap_or_default().cast_unsigned())
        });
        let resolve = |id: Option<i32>| player(reader.entities()?, EntityIndex::from_signed(id?)?);
        if let (Some((source, team @ (2 | 3))), Some((_, enemy @ (2 | 3)))) =
            (resolve(attacker), resolve(victim))
            && source == slot
            && team != enemy
        {
            reports += 1;
            flagged += u32::from(flags & HEADSHOT != 0);
        }
    }
    Ok((reports, flagged))
}

fn final_bullet_counts(path: &Path, slot: u8) -> TestResult<(u32, u32)> {
    let summary = MessageSelection::new(["CCitadelUserMsg_PostMatchDetails"])?;
    let mut reader = Demo::open(path)?.into_message_reader();
    while let Some(header) = reader.next_header()? {
        let protos = reader.proto_set();
        if !summary.contains(protos, header.message_id) {
            continue;
        }
        let body = reader.read_body()?;
        return with_proto_set!(protos, p => {
            let details = decode::<p::CCitadelUserMsgPostMatchDetails>(body)?;
            let info = p::decode_match_details(&details)?.match_info.ok_or("no match information")?;
            let totals = info.players.iter().find(|p| p.player_slot == Some(u32::from(slot)))
                .and_then(|p| p.stats.last()).ok_or("no final statistics")?;
            let reported_value = |name: &str| {
                let id = info.custom_user_stats.iter().find(|s| s.name.as_deref() == Some(name))?.id?;
                totals.custom_user_stats.iter().find(|s| s.id == Some(id))?.value
            };
            Ok((reported_value("Enemy Hero Accuracy##Hits").ok_or("no hits")?,
                reported_value("Enemy Hero Accuracy##Headshots").ok_or("no headshots")?))
        });
    }
    Err("no match summary".into())
}
