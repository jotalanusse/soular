use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use soular_analysis::AnalysisError;
use soular_demo::DemoError;
use soular_demo::frames::ContainerError;
use soular_game_data::ReplayMapArtwork;
use soular_ids::GameVersion;

use super::{FailureReason, OpenedReplay};

static NEXT_LOAD: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy)]
pub(super) struct LoadLog {
    pub(super) id: u64,
    started: Instant,
}

impl LoadLog {
    pub(super) fn start() -> Self {
        let id = NEXT_LOAD.fetch_add(1, Ordering::Relaxed);
        tracing::info!(event = "replay.started", load_id = id, "loading replay");
        Self {
            id,
            started: Instant::now(),
        }
    }

    pub(super) fn finish(self, result: &Result<OpenedReplay, FailureReason>) {
        match result {
            Ok(opened) => {
                let replay = &opened.replay;
                tracing::info!(
                    event = "replay.loaded",
                    load_id = self.id,
                    elapsed_ms = self.started.elapsed().as_millis(),
                    game_version = replay.game_version.0,
                    player_count = replay.roster.len(),
                    transcript_count = replay.transcript.len(),
                    map_available = replay.map.is_some(),
                    "replay loaded"
                );
            }
            Err(FailureReason::Panic(_)) => tracing::error!(
                event = "replay.worker_panicked",
                load_id = self.id,
                elapsed_ms = self.started.elapsed().as_millis(),
                "replay worker panicked"
            ),
            Err(FailureReason::Analysis(AnalysisError::Canceled)) => self.cancel("worker"),
            Err(reason) => tracing::warn!(
                event = "replay.failed",
                load_id = self.id,
                elapsed_ms = self.started.elapsed().as_millis(),
                reason = %reason.variant(),
                game_version = reason.unsupported_version(),
                os_error = std::error::Error::source(reason)
                    .and_then(|error| error.downcast_ref::<std::io::Error>())
                    .and_then(std::io::Error::raw_os_error),
                "could not load replay"
            ),
        }
    }

    pub(super) fn cancel(self, reason: &'static str) {
        tracing::info!(
            event = "replay.canceled",
            load_id = self.id,
            elapsed_ms = self.started.elapsed().as_millis(),
            reason,
            "replay load canceled"
        );
    }
}

impl FailureReason {
    pub(in crate::replay) fn variant(&self) -> String {
        match self {
            Self::Open(error) => format!("Open::{}", demo_failure(error)),
            Self::Analysis(error) => analysis_failure(error),
            Self::Panic(_) => "Panic".to_owned(),
        }
    }

    fn unsupported_version(&self) -> Option<u32> {
        if let Self::Open(DemoError::UnknownGameVersion { game_version })
        | Self::Analysis(
            AnalysisError::Demo(DemoError::UnknownGameVersion { game_version })
            | AnalysisError::MissingViewSet { game_version },
        ) = self
        {
            Some(game_version.0)
        } else {
            None
        }
    }
}

pub(super) fn scan_started(
    load_id: u64,
    game_version: GameVersion,
    file_bytes: Option<u64>,
    artwork: Option<&ReplayMapArtwork>,
) {
    tracing::debug!(
        event = "replay.scan_started",
        load_id,
        game_version = game_version.0,
        file_bytes,
        "scanning replay"
    );
    if artwork.is_none() {
        tracing::warn!(
            event = "replay.map_unavailable",
            load_id,
            game_version = game_version.0,
            "no matching map artwork, using core spatial data"
        );
    }
}

pub(super) fn scanned(load_id: u64, started: Instant) {
    tracing::debug!(
        event = "replay.scanned",
        load_id,
        elapsed_ms = started.elapsed().as_millis(),
        "replay scan complete"
    );
}

pub(super) fn prepared(load_id: u64, started: Instant) {
    tracing::debug!(
        event = "replay.prepared",
        load_id,
        elapsed_ms = started.elapsed().as_millis(),
        "replay views prepared"
    );
}

fn demo_failure(error: &DemoError) -> &'static str {
    match error {
        DemoError::DemoUnreadable { .. } => "DemoUnreadable",
        DemoError::Container(error) => match error {
            ContainerError::InputUnreadable { .. } => "Container::InputUnreadable",
            ContainerError::UnsupportedSource1Demo => "Container::UnsupportedSource1Demo",
            ContainerError::InvalidMagic { .. } => "Container::InvalidMagic",
            ContainerError::ReadPastEnd { .. } => "Container::ReadPastEnd",
            ContainerError::InvalidVarint { .. } => "Container::InvalidVarint",
            ContainerError::LimitExceeded { .. } => "Container::LimitExceeded",
            ContainerError::Decompression { .. } => "Container::Decompression",
            ContainerError::AfterError => "Container::AfterError",
            ContainerError::NoPendingBody => "Container::NoPendingBody",
        },
        DemoError::MissingFileHeader { .. } => "MissingFileHeader",
        DemoError::NoFrames => "NoFrames",
        DemoError::UnknownGameVersion { .. } => "UnknownGameVersion",
        DemoError::MissingGameVersion => "MissingGameVersion",
        DemoError::UnknownMessageType { .. } => "UnknownMessageType",
        DemoError::UnqualifiedMessageType { .. } => "UnqualifiedMessageType",
        DemoError::Decode { .. } => "Decode",
        DemoError::InvalidPacketFrame { .. } => "InvalidPacketFrame",
        DemoError::InvalidFullPacketPosition { .. } => "InvalidFullPacketPosition",
        DemoError::NoFullPacketAtOrBefore { .. } => "NoFullPacketAtOrBefore",
        DemoError::NoSignonTables => "NoSignonTables",
        DemoError::SignonTablesUnreadable { .. } => "SignonTablesUnreadable",
        DemoError::NoEntities => "NoEntities",
        DemoError::EntitiesUnreadable { .. } => "EntitiesUnreadable",
        DemoError::MissingSchema { .. } => "MissingSchema",
        DemoError::AfterError => "AfterError",
        DemoError::NoPendingBody => "NoPendingBody",
        DemoError::InvalidMessageList { .. } => "InvalidMessageList",
        DemoError::Entity { .. } => "Entity",
        DemoError::StringTable { .. } => "StringTable",
        DemoError::DecodeMessage { .. } => "DecodeMessage",
    }
}

fn analysis_failure(error: &AnalysisError) -> String {
    let name = match error {
        AnalysisError::Demo(error) => return format!("Analysis::Demo::{}", demo_failure(error)),
        AnalysisError::EmptyPlan => "EmptyPlan",
        AnalysisError::Canceled => "Canceled",
        AnalysisError::MissingViewSet { .. } => "MissingViewSet",
        AnalysisError::MissingMessage { .. } => "MissingMessage",
        AnalysisError::Decode { .. } => "Decode",
        AnalysisError::MissingClass { .. } => "MissingClass",
        AnalysisError::SchemaChanged { .. } => "SchemaChanged",
        AnalysisError::MissingField { .. } => "MissingField",
        AnalysisError::UnsupportedMode { .. } => "UnsupportedMode",
        AnalysisError::MissingMatchStart => "MissingMatchStart",
        AnalysisError::MissingVictory { .. } => "MissingVictory",
        AnalysisError::TickRegression { .. } => "TickRegression",
        AnalysisError::MissingTickInterval => "MissingTickInterval",
        AnalysisError::MissingServerStartTick => "MissingServerStartTick",
        AnalysisError::MissingMatchClock => "MissingMatchClock",
        AnalysisError::UnresolvedVictim { .. } => "UnresolvedVictim",
        AnalysisError::UnresolvedStatueRecipient { .. } => "UnresolvedStatueRecipient",
        AnalysisError::MissingCreditBaseline { .. } => "MissingCreditBaseline",
        AnalysisError::CreditDecreased { .. } => "CreditDecreased",
    };
    format!("Analysis::{name}")
}
