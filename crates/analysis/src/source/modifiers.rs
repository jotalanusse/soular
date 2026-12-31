use std::collections::HashSet;
use std::io::Read;
use std::sync::LazyLock;

use soular_demo::DemoError;
use soular_demo::entities::EntityReader;
use soular_demo::ids::{StringToken, Tick};
use soular_demo::tables::ModifierChangeKind;

use super::{Collector, Projection};
use crate::transcript::player_by_handle;
use crate::{AnalysisError, GameTick, Observation, PlayerMetric};

impl Collector {
    pub(super) fn tracks_modifiers(&self) -> bool {
        self.tracks_parries()
            || self.transcript.is_some()
            || self.players.contains_key(&PlayerMetric::GoldenStatueBuffs)
    }

    pub(super) fn collect_modifiers(
        &mut self,
        tick: GameTick,
        reader: &EntityReader<impl Read>,
        projection: &Projection,
        mut melee: Option<&mut super::melee::Contacts>,
    ) -> Result<(), AnalysisError> {
        let Some(entities) = reader.entities() else {
            return Ok(());
        };
        let mut awards = self.players.get_mut(&PlayerMetric::GoldenStatueBuffs);
        let changes = reader
            .string_tables()
            .modifier_changes(reader.row_changes())
            .map_err(|source| DemoError::StringTable {
                tick: Tick::Game(tick),
                source,
            })?;
        for change in changes {
            if change.kind == ModifierChangeKind::Removed {
                continue;
            }
            let modifier = change.modifier;
            if change.kind == ModifierChangeKind::Applied
                && let Some(melee) = melee.as_deref_mut()
            {
                melee.parry(&modifier);
            }
            if let Some(series) = awards.as_deref_mut()
                && change.kind == ModifierChangeKind::Applied
                && golden_statue_modifier(modifier.subclass)
            {
                let subject =
                    player_by_handle(entities, modifier.parent, projection.resolve_player)
                        .ok_or(AnalysisError::UnresolvedStatueRecipient { tick })?;
                series.push(Observation {
                    tick,
                    subject,
                    amount: 1,
                });
            }
            if let Some(transcript) = &mut self.transcript {
                transcript.collect_bridge_modifier(
                    tick,
                    &modifier,
                    entities,
                    projection.resolve_player,
                );
            }
        }
        Ok(())
    }
}

fn golden_statue_modifier(token: StringToken) -> bool {
    static MODIFIERS: LazyLock<HashSet<StringToken>> = LazyLock::new(|| {
        [
            "ammo",
            "bulletresist",
            "cd",
            "firerate",
            "hp",
            "movespeed",
            "range",
            "spirit",
            "spiritresist",
            "wp",
        ]
        .into_iter()
        .flat_map(|stat| {
            ["", "_lv2", "_lv3"].map(|tier| {
                StringToken::from_name(&format!(
                    "{stat}_permanent_pickup{tier}/modifier_permanent_pickup"
                ))
            })
        })
        .collect()
    });
    MODIFIERS.contains(&token)
}
