use std::rc::Rc;

use gpui_kit::component::Disableable as _;
use gpui_kit::{
    Context, Div, InteractiveElement as _, ParentElement as _, Pixels, Stateful, Styled as _, div,
};
use soular_game_data::HeroArt;

use super::{Score, scoreboard_panel};
use crate::artwork::{Tone, portrait};
use crate::format::MISSING;
use crate::hero_portrait::hero_icon;
use crate::library::model::{SavedHistory, SavedParticipant};
use crate::replay::team_label::team_label;
use crate::theme::size;

pub(crate) fn saved_scoreboard<T: 'static>(
    history: &SavedHistory,
    elapsed_ms: u64,
    width: Pixels,
    cx: &Context<T>,
    open: impl Fn(&mut T, String, &mut Context<T>) + 'static,
) -> Stateful<Div> {
    let open = Rc::new(open);
    let clock = div()
        .debug_selector(move || format!("saved-time-{elapsed_ms}"))
        .child(super::super::layout::axis_text(
            crate::format::Clock(elapsed_ms / 1000).to_string(),
            cx,
        ));
    scoreboard_panel(width, Some(clock), cx, |team, columns| {
        let readings = history
            .players
            .iter()
            .enumerate()
            .filter(|(_, player)| player.team == team)
            .map(|(index, player)| {
                let (name, score) = reading(player, elapsed_ms);
                (index, player, name, score)
            })
            .collect::<Vec<_>>();
        let total = Score::sum(readings.iter().map(|(_, _, _, score)| *score));
        let rows = readings.into_iter().map(|(index, player, name, score)| {
            let art = player
                .hero_id
                .and_then(|hero| portrait(hero, HeroArt::SmallPortrait));
            let icon = hero_icon(art, "library", name, size::PORTRAIT, Tone::Original)
                .debug_selector(move || format!("score-account-icon-{index}"));
            let row = columns
                .player(player.slot, name.to_owned().into(), icon, score, cx)
                .debug_selector(move || format!("score-player-{index}"));
            let Some(id) = player.player_id.clone() else {
                return row.disabled(true);
            };
            let open = Rc::clone(&open);
            row.cursor_pointer()
                .on_click(cx.listener(move |view, _, _, cx| open(view, id.clone(), cx)))
        });
        let heading = team_label("score", team, cx).min_h(size::CONTROL);
        columns.team(team, heading, rows, ("Team total", total), cx)
    })
}

fn reading(player: &SavedParticipant, elapsed_ms: u64) -> (&str, Score) {
    let Some(sample) = player.sample_at(elapsed_ms) else {
        return (MISSING, Score::default());
    };
    let end = player
        .names
        .partition_point(|entry| entry.tick <= sample.tick);
    let name = player.names[..end]
        .last()
        .map_or(MISSING, |entry| entry.name.as_str());
    let values = sample.values;
    let score = Score {
        kills: values.kills,
        deaths: values.deaths,
        assists: values.assists,
        hero_healing: values.hero_healing,
        hero_damage: values.hero_damage,
        net_worth: values.net_worth,
    };
    (name, score)
}

#[cfg(test)]
mod tests {
    use soular_analysis::{GameTick, LobbyPlayerSlot, MatchTeam};

    use super::*;
    use crate::library::model::{PlayerValues, RecordedName, Sample};

    #[test]
    fn the_name_and_score_advance_together_on_the_first_sample_with_the_change() {
        let player = SavedParticipant {
            player_id: None,
            slot: LobbyPlayerSlot(0),
            team: MatchTeam::Amber,
            hero_id: None,
            names: vec![
                RecordedName {
                    tick: GameTick(11),
                    name: "First".into(),
                },
                RecordedName {
                    tick: GameTick(30),
                    name: "Second".into(),
                },
            ],
            samples: [(10, 0), (20, 1), (30, 2)]
                .map(|(tick, kills)| Sample {
                    tick: GameTick(tick),
                    elapsed_ms: u64::from(tick) * 1000,
                    values: PlayerValues {
                        kills: Some(kills),
                        ..Default::default()
                    },
                })
                .into(),
        };
        for (elapsed_ms, expected_name, kills) in [
            (9_999, MISSING, None),
            (10_000, MISSING, Some(0)),
            (20_000, "First", Some(1)),
            (29_999, "First", Some(1)),
            (30_000, "Second", Some(2)),
        ] {
            let (name, score) = reading(&player, elapsed_ms);
            assert_eq!((name, score.kills), (expected_name, kills));
            assert_eq!(score.net_worth, None);
        }
    }
}
