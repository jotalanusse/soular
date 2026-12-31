mod bullets;

use soular_analysis::{PlayerMetric, ReplayPlan};
use soular_corpus::Corpus;
use soular_test_support::TestResult;

#[test]
fn melee_parries_credit_the_defender_and_stunned_attacker_on_the_contact_tick() -> TestResult {
    let Some(demo) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let replay = ReplayPlan::new([
        PlayerMetric::MeleeParries,
        PlayerMetric::TimesParried,
        PlayerMetric::IncomingMeleeAttacks,
    ])
    .open(&demo.path)?;
    let parries = replay
        .player_series(PlayerMetric::MeleeParries)
        .ok_or("missing parries")?;
    let stopped = replay
        .player_series(PlayerMetric::TimesParried)
        .ok_or("missing parried attacks")?;
    let incoming = replay
        .player_series(PlayerMetric::IncomingMeleeAttacks)
        .ok_or("missing incoming attacks")?;
    let pairs = parries
        .iter()
        .zip(stopped)
        .map(|(parry, attack)| {
            assert_eq!(parry.tick, attack.tick);
            assert_eq!(parry.subject.team, attack.subject.team.opponent());
            assert!(incoming.contains(parry));
            (
                parry.tick.0,
                parry.subject.lobby_player_slot.0,
                attack.subject.lobby_player_slot.0,
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(parries.len(), stopped.len());
    assert_eq!(
        pairs,
        [
            (22_247, 6, 9),
            (27_375, 5, 9),
            (50_689, 5, 9),
            (72_083, 12, 4),
            (125_128, 3, 9),
            (125_527, 3, 12),
            (126_851, 2, 9),
            (140_232, 5, 9),
            (186_093, 5, 8),
            (186_963, 12, 1),
            (236_295, 3, 9),
        ]
    );
    assert_eq!(incoming.len(), 273);
    Ok(())
}

#[test]
fn landed_melee_counts_each_enemy_hit_and_excludes_parries_and_secondary_damage() -> TestResult {
    let Some(demo) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    for (metric, total, first) in [
        (PlayerMetric::LightMeleeHits, 58, (13_630, 3)),
        (PlayerMetric::HeavyMeleeHits, 204, (5_004, 10)),
    ] {
        let replay = ReplayPlan::new([metric]).open(&demo.path)?;
        let hits = replay.player_series(metric).ok_or("no landed melee")?;
        assert_eq!(hits.len(), total, "{metric:?}");
        let contact = hits.first().ok_or("no first contact")?;
        assert_eq!((contact.tick.0, contact.subject.lobby_player_slot.0), first);
        assert!(hits.iter().all(|hit| hit.amount == 1));
        assert!(!hits.iter().any(|hit| hit.tick.0 == 22_247));
        assert_eq!(
            hits.iter().filter(|hit| hit.tick.0 == 25_172).count(),
            usize::from(metric == PlayerMetric::LightMeleeHits)
        );
        if metric == PlayerMetric::HeavyMeleeHits {
            let targets = hits
                .iter()
                .filter(|hit| hit.tick.0 == 66_915 && hit.subject.lobby_player_slot.0 == 9);
            assert_eq!(targets.count(), 2);
        }
    }
    Ok(())
}
