use std::io::{self, Write};

use soular_analysis::{Inventories, InventorySlot, Observation, Player, PlayerMetric, ReplayPlan};

#[derive(Debug, Default, PartialEq, Eq)]
struct SlotCounts {
    items: usize,
    empty: usize,
    locked: usize,
    unknown: usize,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os().nth(1).ok_or("expected a replay path")?;
    let replay = plan().open(path)?;
    let deaths = replay
        .player_series(PlayerMetric::Deaths)
        .ok_or("missing deaths")?;
    let inventory = replay.inventories().ok_or("missing inventory")?;

    let mut output = io::stdout().lock();
    writeln!(output, "tick  player  items  empty  locked  unknown")?;
    for death in deaths {
        let slots = slots_at_death(inventory, death);
        writeln!(
            output,
            "{}  {}  {}  {}  {}  {}",
            death.tick,
            death.subject.lobby_player_slot,
            slots.items,
            slots.empty,
            slots.locked,
            slots.unknown
        )?;
    }
    Ok(())
}

fn plan() -> ReplayPlan {
    ReplayPlan::new([PlayerMetric::Deaths]).with_inventories()
}

fn slots_at_death(inventory: &Inventories, death: &Observation<Player>) -> SlotCounts {
    let mut counts = SlotCounts::default();
    for slot in inventory.slots_at(death.subject, death.tick) {
        match slot {
            InventorySlot::Item(_) => counts.items += 1,
            InventorySlot::Empty => counts.empty += 1,
            InventorySlot::Locked => counts.locked += 1,
            InventorySlot::Unavailable => counts.unknown += 1,
        }
    }
    counts
}

#[cfg(test)]
mod tests {
    use soular_analysis::{GameTick, LobbyPlayerSlot};
    use soular_corpus::Corpus;
    use soular_test_support::TestResult;

    use super::*;

    #[test]
    fn a_team_unlock_adds_a_free_slot_between_deaths_with_the_same_item_count() -> TestResult {
        let Some(demo) = Corpus::open_workspace()?.regression_demo()? else {
            return Ok(());
        };
        let replay = plan().open(&demo.path)?;
        let inventory = replay.inventories().ok_or("missing inventory")?;
        let deaths = replay
            .player_series(PlayerMetric::Deaths)
            .ok_or("missing deaths")?
            .iter()
            .filter(|death| death.subject.lobby_player_slot == LobbyPlayerSlot(3))
            .map(|death| (death.tick, slots_at_death(inventory, death)))
            .collect::<std::collections::BTreeMap<_, _>>();

        assert_eq!(
            deaths[&GameTick(45_578)],
            SlotCounts {
                items: 4,
                empty: 5,
                locked: 3,
                unknown: 0
            }
        );
        assert_eq!(
            deaths[&GameTick(61_216)],
            SlotCounts {
                items: 4,
                empty: 6,
                locked: 2,
                unknown: 0
            }
        );
        let known = deaths.values().filter(|slots| slots.unknown == 0);
        assert_eq!(known.clone().count(), 20);
        assert_eq!(known.filter(|slots| slots.empty > 0).count(), 13);
        Ok(())
    }
}
