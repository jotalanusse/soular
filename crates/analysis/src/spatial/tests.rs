use soular_demo::ids::EntitySerial;

use super::history::Recorder;
use super::*;

#[test]
fn zipline_links_are_counted_once_per_retained_allocation() {
    let node = |id, links| ZiplineNode {
        entity: EntityInstance {
            entity_index: EntityIndex::new(id).unwrap(),
            serial_number: EntitySerial(0),
        },
        team: Team(2),
        position: WorldPosition {
            x_units: 0.,
            y_units: 0.,
            z_units: 0.,
        },
        lane: Lane(1),
        distance_units: 0.,
        connections: links,
    };
    let map = |first: Arc<[EntityHandle]>, second: Arc<[EntityHandle]>| {
        let mut ziplines = Recorder::new();
        for entry in [node(1, first), node(2, second)] {
            ziplines.record(entry.entity.entity_index, Some(entry));
        }
        ziplines.flush(GameTick(1));
        ReplayMap {
            bounds: None,
            match_bounds: MatchBounds {
                first_tick: GameTick(1),
                victory_tick: GameTick(2),
                winner: None,
            },
            players: Recorder::new().finish(),
            dead_players: Recorder::new().finish(),
            objectives: Recorder::new().finish(),
            troopers: None,
            ziplines: ziplines.finish(),
        }
        .index_memory()
    };
    let handles = [EntityHandle(7), EntityHandle(13)];
    let links = Arc::from(handles);
    let shared = map(Arc::clone(&links), links);
    let separate = map(Arc::from(handles), Arc::from(handles));
    assert_eq!(shared.total_bytes(), shared.ziplines);
    assert_eq!(
        separate.ziplines - shared.ziplines,
        size_of_val(&handles) + 2 * size_of::<usize>()
    );
}

#[test]
fn travel_follows_continuous_three_dimensional_motion_only_during_the_match() {
    let index = EntityIndex::new(1).unwrap();
    let mut pawn = MapPlayer {
        entity: EntityInstance {
            entity_index: index,
            serial_number: EntitySerial(1),
        },
        player: Player {
            team: MatchTeam::Amber,
            lobby_player_slot: crate::LobbyPlayerSlot(1),
        },
        hero: HeroId(1),
        position: WorldPosition {
            x_units: 0.,
            y_units: 0.,
            z_units: 0.,
        },
        health: Health {
            current: 1,
            maximum: None,
        },
        interpolation_frame: 0,
        is_alive: true,
    };
    let mut players = Recorder::new();
    let mut publish = |tick, value| {
        players.record(index, value);
        players.flush(GameTick(tick));
    };
    publish(0, Some(pawn));
    pawn.position.x_units = 100.;
    publish(1, Some(pawn));
    pawn.position.x_units += 3.;
    pawn.position.y_units += 4.;
    pawn.position.z_units += 12.;
    publish(2, Some(pawn));
    pawn.interpolation_frame += 1;
    pawn.position.x_units = -9000.;
    publish(3, Some(pawn));
    pawn.position.z_units += 0.25;
    publish(4, Some(pawn));
    pawn.is_alive = false;
    pawn.position.z_units += 0.25;
    publish(5, Some(pawn));
    pawn.is_alive = true;
    pawn.position.x_units = 2000.;
    publish(6, Some(pawn));
    publish(7, None);
    pawn.position.y_units = 5000.;
    publish(8, Some(pawn));
    pawn.entity.serial_number = EntitySerial(2);
    pawn.position.z_units = 900.;
    publish(9, Some(pawn));
    pawn.position.x_units += 1.;
    publish(10, Some(pawn));
    pawn.position.x_units += 1.;
    publish(11, Some(pawn));
    let map = ReplayMap {
        bounds: None,
        match_bounds: MatchBounds {
            first_tick: GameTick(1),
            victory_tick: GameTick(10),
            winner: None,
        },
        players: players.finish(),
        dead_players: Recorder::new().finish(),
        objectives: Recorder::new().finish(),
        troopers: None,
        ziplines: Recorder::new().finish(),
    };
    let distances: Vec<_> = map
        .player_travel()
        .map(|step| (step.tick.0, step.distance_units))
        .collect();
    assert_eq!(distances, [(2, 13.), (4, 13.25), (5, 13.5), (10, 14.5)]);
}
