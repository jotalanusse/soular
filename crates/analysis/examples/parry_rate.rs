use std::io::{self, Write};

use soular_analysis::{
    GameTick, LobbyPlayerSlot, Metric, PlayerMetric, ReplayAnalysis, ReplayPlan,
};

struct Contacts {
    parried: u64,
    incoming: u64,
}

impl Contacts {
    fn basis_points(&self) -> Option<u128> {
        let incoming = u128::from(self.incoming);
        (u128::from(self.parried) * 10_000 + incoming / 2).checked_div(incoming)
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args_os().skip(1);
    let path = arguments.next().ok_or("expected a replay path")?;
    let mut slots = Vec::new();
    for argument in arguments {
        let number = argument.to_str().ok_or("expected a lobby slot")?.parse()?;
        slots.push(LobbyPlayerSlot(number));
    }
    let replay = plan().open(path)?;
    let roster = replay.roster().ok_or("missing roster")?;
    for slot in &slots {
        if !roster
            .iter()
            .any(|row| row.player.lobby_player_slot == *slot)
        {
            return Err(format!("no player in lobby slot {slot}").into());
        }
    }
    let contacts = contacts_at(&replay, &slots, replay.bounds().victory_tick)?;
    let mut output = io::stdout().lock();
    write!(output, "{}/{} ", contacts.parried, contacts.incoming)?;
    match contacts.basis_points() {
        Some(rate) => writeln!(output, "{}.{:02}%", rate / 100, rate % 100)?,
        None => writeln!(output, "unavailable")?,
    }
    Ok(())
}

fn plan() -> ReplayPlan {
    ReplayPlan::new([
        Metric::Roster,
        PlayerMetric::MeleeParries.into(),
        PlayerMetric::IncomingMeleeAttacks.into(),
    ])
}

fn contacts_at(
    replay: &ReplayAnalysis,
    slots: &[LobbyPlayerSlot],
    tick: GameTick,
) -> Result<Contacts, &'static str> {
    let total = |metric| -> Result<u64, &'static str> {
        let series = replay.player_series(metric).ok_or("missing melee series")?;
        Ok(series
            .iter()
            .filter(|row| row.tick <= tick)
            .filter(|row| slots.is_empty() || slots.contains(&row.subject.lobby_player_slot))
            .map(|row| u64::from(row.amount))
            .sum())
    };
    Ok(Contacts {
        parried: total(PlayerMetric::MeleeParries)?,
        incoming: total(PlayerMetric::IncomingMeleeAttacks)?,
    })
}

#[cfg(test)]
mod tests {
    use soular_corpus::Corpus;
    use soular_test_support::TestResult;

    use super::*;

    #[test]
    fn the_selected_players_pool_contacts_published_through_the_cursor() -> TestResult {
        let Some(demo) = Corpus::open_workspace()?.regression_demo()? else {
            return Ok(());
        };
        let replay = plan().open(&demo.path)?;
        let slots = [LobbyPlayerSlot(5), LobbyPlayerSlot(6)];
        let at = |tick| contacts_at(&replay, &slots, tick);
        assert_eq!(at(replay.bounds().first_tick)?.basis_points(), None);
        assert_eq!(at(GameTick(22_246))?.parried, 0);
        assert_eq!(at(GameTick(22_247))?.parried, 1);
        let result = at(replay.bounds().victory_tick)?;
        assert_eq!((result.parried, result.incoming), (5, 83));
        assert_eq!(result.basis_points(), Some(602));
        Ok(())
    }
}
