use std::io::Read;
use std::path::Path;

use soular_demo::DemoError;
use soular_demo::frames::FrameReader;
use soular_demo::ids::{MessageId, Tick};
use soular_demo::messages::{MessageHeader, MessageReader, MessageSource};
use soular_demo::protos::{ProtoSet, ProtobufMessage, with_proto_set};

use crate::replay::{ReplayFeature, input};
use crate::{AnalysisError, GameVersion, MatchId, ReplayPlan, ScanStatistics};

use super::messages::{GameOver, decode_message, message_ids};

/// The recording's build and the match identity and start time published together by Valve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatchStart {
    pub game_version: GameVersion,
    pub match_id: MatchId,
    /// UTC match start in Unix seconds.
    pub start_time: u32,
}

impl MatchStart {
    /// Streams raw or Zstandard replay headers without decoding entities. Check the returned
    /// match ID and build against the saved match before attaching the timestamp.
    pub fn open(path: impl AsRef<Path>) -> Result<Option<Self>, AnalysisError> {
        let frames = FrameReader::new(input(path.as_ref())?).map_err(DemoError::from)?;
        let mut reader = MessageReader::new(frames)?;
        let game_over = GameOver::new(reader.proto_set())?;
        while let Some(header) = reader.next_header()? {
            if matches!(header.tick, Tick::Game(_))
                && game_over.ids.contains(&header.message_id)
                && game_over.read(reader.read_body()?, header.tick)?.is_some()
            {
                return StartReader::new(&reader)?.read_remaining(
                    reader,
                    &mut ScanStatistics::default(),
                    |_| Ok(()),
                );
            }
        }
        Ok(None)
    }

    fn from_fields(
        game_version: GameVersion,
        match_id: Option<u64>,
        start_time: Option<u32>,
    ) -> Option<Self> {
        Some(Self {
            game_version,
            match_id: MatchId(match_id.filter(|&id| id != 0 && id != u64::MAX)?),
            start_time: start_time.filter(|&time| time != 0 && time != u32::MAX)?,
        })
    }

    pub(super) fn for_match(self, expected: Option<MatchId>) -> Option<u32> {
        (Some(self.match_id) == expected).then_some(self.start_time)
    }
}

pub(super) struct StartReader {
    ids: Vec<MessageId>,
    game_version: GameVersion,
    start: Option<MatchStart>,
}

impl StartReader {
    pub(super) fn for_plan(
        plan: &ReplayPlan,
        reader: &MessageReader<impl Read>,
    ) -> Result<Option<Self>, AnalysisError> {
        plan.features
            .contains(&ReplayFeature::MatchStartTime)
            .then(|| Self::new(reader))
            .transpose()
    }

    fn new(reader: &MessageReader<impl Read>) -> Result<Self, AnalysisError> {
        let proto_set = reader.proto_set();
        Ok(Self {
            ids: with_proto_set!(proto_set, protos => message_ids::<protos::CCitadelUserMsgPostMatchDetails>(proto_set))?,
            game_version: reader.game_version(),
            start: None,
        })
    }

    pub(super) fn observe(
        &mut self,
        header: MessageHeader,
        reader: &mut impl MessageSource,
        statistics: &mut ScanStatistics,
    ) -> Result<(), AnalysisError> {
        if self.start.is_none() && self.ids.contains(&header.message_id) {
            statistics.decoded_message_count += 1;
            self.start = decode_start(
                self.game_version,
                reader.proto_set(),
                header.tick,
                reader.read_body()?,
            )?;
        }
        Ok(())
    }

    pub(super) fn read_remaining(
        mut self,
        mut reader: MessageReader<impl Read>,
        statistics: &mut ScanStatistics,
        mut progress: impl FnMut(u64) -> Result<(), AnalysisError>,
    ) -> Result<Option<MatchStart>, AnalysisError> {
        while self.start.is_none()
            && let Some(header) = reader.next_header()?
        {
            progress(reader.frame_reader().offset_bytes())?;
            statistics.message_header_count += 1;
            self.observe(header, &mut reader, statistics)?;
        }
        statistics.input_offset_bytes = reader.frame_reader().offset_bytes();
        Ok(self.start)
    }
}

fn decode_start(
    game_version: GameVersion,
    proto_set: ProtoSet,
    tick: Tick,
    body: &[u8],
) -> Result<Option<MatchStart>, AnalysisError> {
    with_proto_set!(proto_set, protos => {
        let details = decode_message::<protos::CCitadelUserMsgPostMatchDetails>(body, tick)?;
        let summary = protos::decode_match_details(&details).map_err(|source| AnalysisError::Decode {
            message: protos::CCitadelUserMsgPostMatchDetails::message_layout().name,
            tick,
            source,
        })?;
        Ok(summary.match_info.and_then(|info| MatchStart::from_fields(game_version, info.match_id, info.start_time)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUILD: GameVersion = GameVersion(1);
    const START: u32 = 1_794_433_697;

    #[test]
    fn missing_and_placeholder_fields_never_supply_a_date() {
        for id in [None, Some(0), Some(u64::MAX)] {
            assert_eq!(MatchStart::from_fields(BUILD, id, Some(START)), None);
        }
        for time in [None, Some(0), Some(u32::MAX)] {
            assert_eq!(MatchStart::from_fields(BUILD, Some(42), time), None);
        }
    }

    #[test]
    fn only_matching_game_rules_can_use_the_published_time() {
        let start = MatchStart {
            game_version: BUILD,
            match_id: MatchId(42),
            start_time: START,
        };
        assert_eq!(start.for_match(None), None);
        assert_eq!(start.for_match(Some(MatchId(24))), None);
        assert_eq!(start.for_match(Some(MatchId(42))), Some(START));
    }
}
