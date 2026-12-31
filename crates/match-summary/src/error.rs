use soular_demo::DemoError;
use soular_demo::ids::GameTick;
use soular_demo::protos::DecodeError;

#[derive(Debug, thiserror::Error)]
pub enum MatchSummaryError {
    #[error("the demo cannot be read")]
    Demo(#[from] DemoError),
    #[error("{message} at tick {tick} does not decode")]
    Decode {
        message: &'static str,
        tick: GameTick,
        source: DecodeError,
    },
    #[error("{message} arrives during the signon")]
    SignonMessage { message: &'static str },
    #[error("the post-match summary has no {field}")]
    MissingField { field: &'static str },
    #[error("the demo has no post-match summary")]
    MissingSummary,
    #[error("the post-match summary at tick {tick} follows no non-test victory")]
    MissingVictory { tick: GameTick },
    #[error("the demo has a second post-match summary at tick {tick}")]
    DuplicateSummary { tick: GameTick },
    #[error("the post-match summary has no players")]
    NoPlayers,
    #[error("the post-match summary lists an account twice")]
    DuplicateAccount,
}
