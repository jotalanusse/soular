use soular_demo::DemoError;
use soular_demo::frames::DemoEnd;
use soular_demo::protos::DecodeError;

use crate::{GameTick, GameVersion, LobbyPlayerSlot, PlayerMetric};

#[derive(Debug, thiserror::Error)]
pub enum AnalysisError {
    #[error("the demo cannot be read")]
    Demo(#[from] DemoError),
    #[error(
        "analysis requires a metric, spatial data, world objectives, the match clock, the match start time, hero states, ability cooldowns, player counters or the transcript"
    )]
    EmptyPlan,
    #[error("replay analysis canceled")]
    Canceled,
    #[error("game version {game_version} has no entity views")]
    MissingViewSet { game_version: GameVersion },
    #[error("the replay has no binding for {name}")]
    MissingMessage { name: &'static str },
    #[error("{message} at tick {tick} does not decode")]
    Decode {
        message: &'static str,
        tick: soular_demo::ids::Tick,
        source: DecodeError,
    },
    #[error("entity schema has no {name} class")]
    MissingClass { name: &'static str },
    #[error("the entity schema changed at tick {tick}")]
    SchemaChanged { tick: GameTick },
    #[error("cannot bind entity field {class_name}.{field_name}")]
    MissingField {
        class_name: &'static str,
        field_name: &'static str,
        source: soular_demo::entities::SchemaError,
    },
    #[error("match metrics support normal mode; this replay reports mode {mode}")]
    UnsupportedMode { mode: u32 },
    #[error("the replay reached victory without publishing the start of live play")]
    MissingMatchStart,
    #[error("the replay ended before the first non-test victory ({end:?})")]
    MissingVictory { end: Option<DemoEnd> },
    #[error("replay tick {tick} follows later tick {last_tick}")]
    TickRegression { last_tick: GameTick, tick: GameTick },
    #[error("the replay has no valid server tick interval")]
    MissingTickInterval,
    #[error("the replay has no valid server start tick")]
    MissingServerStartTick,
    #[error("the replay has no valid match clock at the start of live play")]
    MissingMatchClock,
    #[error("the death at tick {tick} has no resolved roster player")]
    UnresolvedVictim { tick: GameTick },
    #[error("the golden statue buff at tick {tick} has no resolved roster player")]
    UnresolvedStatueRecipient { tick: GameTick },
    #[error("{metric:?} for lobby slot {lobby_player_slot} has no zero baseline at tick {tick}")]
    MissingCreditBaseline {
        metric: PlayerMetric,
        lobby_player_slot: LobbyPlayerSlot,
        tick: GameTick,
    },
    #[error("{metric:?} for lobby slot {lobby_player_slot} decreased at tick {tick}")]
    CreditDecreased {
        metric: PlayerMetric,
        lobby_player_slot: LobbyPlayerSlot,
        tick: GameTick,
    },
}

#[cfg(test)]
mod tests {
    use std::error::Error;

    use super::*;

    #[test]
    fn a_demo_error_is_the_source_under_its_own_message() {
        let error = AnalysisError::from(DemoError::NoFrames);
        assert!(error.source().is_some_and(<dyn Error>::is::<DemoError>));
        assert_ne!(error.to_string(), DemoError::NoFrames.to_string());
    }
}
