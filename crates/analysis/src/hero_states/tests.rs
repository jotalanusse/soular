use super::*;

#[test]
fn an_unfinished_death_uses_each_deadline_only_after_its_publication() {
    let slot = LobbyPlayerSlot(1);
    let mut states = HeroStates::default();
    let publish = |states: &mut HeroStates, tick, deadline| {
        let frame = HeroFrame {
            pawn: None,
            spectator_health: Health {
                current: 0,
                maximum: None,
            },
            kill_streak: 0,
            life: HeroLife::dead(deadline),
        };
        states.record_packet(
            GameTick(tick),
            std::iter::once(HeroObservation {
                slot,
                lane: None,
                frame,
            }),
        );
    };
    let seconds = |states: &HeroStates, tick, now| {
        states
            .at(slot, GameTick(tick))
            .and_then(|frame| frame.life.respawn_seconds(now))
    };
    publish(&mut states, 10, 0.0);
    assert_eq!(states.at(slot, GameTick(9)), None);
    assert_eq!(
        states.at(slot, GameTick(10)).map(|frame| frame.life),
        Some(HeroLife::Dead { respawn_time: None })
    );
    publish(&mut states, 11, 19.5);
    assert_eq!(seconds(&states, 11, 10.0), Some(9.5));
    publish(&mut states, 12, 16.0);
    publish(&mut states, 12, 14.0);
    assert_eq!(seconds(&states, 12, 11.0), Some(3.0));
    assert_eq!(seconds(&states, 11, 10.0), Some(9.5));
    assert_eq!(seconds(&states, 20, 16.0), Some(0.0));
    assert_eq!(states.changes(slot).len(), 3);
    states.record_packet(GameTick(21), std::iter::empty());
    assert_eq!(states.at(slot, GameTick(21)), None);
    assert_eq!(seconds(&states, 20, 16.0), Some(0.0));
}
