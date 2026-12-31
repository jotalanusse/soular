use std::fmt;

pub const COMPRESSED_FLAG: u32 = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CommandKind {
    Stop,
    FileHeader,
    FileInfo,
    SyncTick,
    SendTables,
    ClassInfo,
    StringTables,
    Packet,
    SignonPacket,
    ConsoleCommand,
    CustomData,
    CustomDataCallbacks,
    UserCommand,
    FullPacket,
    SaveGame,
    SpawnGroups,
    AnimationData,
    AnimationHeader,
    Recovery,
    Unknown(u32),
}

impl CommandKind {
    pub const KNOWN: [Self; 19] = [
        Self::Stop,
        Self::FileHeader,
        Self::FileInfo,
        Self::SyncTick,
        Self::SendTables,
        Self::ClassInfo,
        Self::StringTables,
        Self::Packet,
        Self::SignonPacket,
        Self::ConsoleCommand,
        Self::CustomData,
        Self::CustomDataCallbacks,
        Self::UserCommand,
        Self::FullPacket,
        Self::SaveGame,
        Self::SpawnGroups,
        Self::AnimationData,
        Self::AnimationHeader,
        Self::Recovery,
    ];

    /// `id` must exclude the compression flag.
    pub fn from_id(command_id: u32) -> Self {
        Self::KNOWN
            .get(command_id as usize)
            .copied()
            .unwrap_or(Self::Unknown(command_id))
    }

    pub fn id(self) -> u32 {
        match self {
            Self::Stop => 0,
            Self::FileHeader => 1,
            Self::FileInfo => 2,
            Self::SyncTick => 3,
            Self::SendTables => 4,
            Self::ClassInfo => 5,
            Self::StringTables => 6,
            Self::Packet => 7,
            Self::SignonPacket => 8,
            Self::ConsoleCommand => 9,
            Self::CustomData => 10,
            Self::CustomDataCallbacks => 11,
            Self::UserCommand => 12,
            Self::FullPacket => 13,
            Self::SaveGame => 14,
            Self::SpawnGroups => 15,
            Self::AnimationData => 16,
            Self::AnimationHeader => 17,
            Self::Recovery => 18,
            Self::Unknown(command_id) => command_id,
        }
    }

    /// Valve's protobuf message type of the frame body; `None` for unknown ids.
    pub fn message_type_name(self) -> Option<&'static str> {
        Some(match self {
            Self::Stop => "CDemoStop",
            Self::FileHeader => "CDemoFileHeader",
            Self::FileInfo => "CDemoFileInfo",
            Self::SyncTick => "CDemoSyncTick",
            Self::SendTables => "CDemoSendTables",
            Self::ClassInfo => "CDemoClassInfo",
            Self::StringTables => "CDemoStringTables",
            Self::Packet | Self::SignonPacket => "CDemoPacket",
            Self::ConsoleCommand => "CDemoConsoleCmd",
            Self::CustomData => "CDemoCustomData",
            Self::CustomDataCallbacks => "CDemoCustomDataCallbacks",
            Self::UserCommand => "CDemoUserCmd",
            Self::FullPacket => "CDemoFullPacket",
            Self::SaveGame => "CDemoSaveGame",
            Self::SpawnGroups => "CDemoSpawnGroups",
            Self::AnimationData => "CDemoAnimationData",
            Self::AnimationHeader => "CDemoAnimationHeader",
            Self::Recovery => "CDemoRecovery",
            Self::Unknown(_) => return None,
        })
    }

    /// `unknown` for unknown ids; `Display` includes the numeric id.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stop => "stop",
            Self::FileHeader => "file_header",
            Self::FileInfo => "file_info",
            Self::SyncTick => "sync_tick",
            Self::SendTables => "send_tables",
            Self::ClassInfo => "class_info",
            Self::StringTables => "string_tables",
            Self::Packet => "packet",
            Self::SignonPacket => "signon_packet",
            Self::ConsoleCommand => "console_command",
            Self::CustomData => "custom_data",
            Self::CustomDataCallbacks => "custom_data_callbacks",
            Self::UserCommand => "user_command",
            Self::FullPacket => "full_packet",
            Self::SaveGame => "save_game",
            Self::SpawnGroups => "spawn_groups",
            Self::AnimationData => "animation_data",
            Self::AnimationHeader => "animation_header",
            Self::Recovery => "recovery",
            Self::Unknown(_) => "unknown",
        }
    }
}

impl fmt::Display for CommandKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Self::Unknown(command_id) = self {
            write!(formatter, "unknown({command_id})")
        } else {
            formatter.write_str(self.as_str())
        }
    }
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;

    #[test]
    fn every_known_kind_has_its_position_as_id() -> TestResult {
        for (position, kind) in CommandKind::KNOWN.into_iter().enumerate() {
            assert_eq!(
                usize::try_from(kind.id())?,
                position,
                "{kind}: the id is the position in KNOWN"
            );
            assert_eq!(
                CommandKind::from_id(kind.id()),
                kind,
                "{kind}: the id maps back to the kind"
            );
        }
        Ok(())
    }

    #[test]
    fn unknown_ids_are_kept() {
        assert_eq!(CommandKind::from_id(34), CommandKind::Unknown(34));
        assert_eq!(CommandKind::Unknown(34).id(), 34);
        assert_eq!(CommandKind::Unknown(34).to_string(), "unknown(34)");
    }

    #[test]
    fn names_are_snake_case_and_distinct() {
        assert_eq!(CommandKind::SignonPacket.as_str(), "signon_packet");
        let mut names: Vec<&str> = CommandKind::KNOWN.map(CommandKind::as_str).to_vec();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), CommandKind::KNOWN.len());
    }

    #[test]
    fn command_ids_match_valves_protobuf_enum() -> TestResult {
        use soular_protos::EDemoCommands;

        let expected = [
            (CommandKind::Stop, EDemoCommands::DemStop),
            (CommandKind::FileHeader, EDemoCommands::DemFileHeader),
            (CommandKind::FileInfo, EDemoCommands::DemFileInfo),
            (CommandKind::SyncTick, EDemoCommands::DemSyncTick),
            (CommandKind::SendTables, EDemoCommands::DemSendTables),
            (CommandKind::ClassInfo, EDemoCommands::DemClassInfo),
            (CommandKind::StringTables, EDemoCommands::DemStringTables),
            (CommandKind::Packet, EDemoCommands::DemPacket),
            (CommandKind::SignonPacket, EDemoCommands::DemSignonPacket),
            (CommandKind::ConsoleCommand, EDemoCommands::DemConsoleCmd),
            (CommandKind::CustomData, EDemoCommands::DemCustomData),
            (
                CommandKind::CustomDataCallbacks,
                EDemoCommands::DemCustomDataCallbacks,
            ),
            (CommandKind::UserCommand, EDemoCommands::DemUserCmd),
            (CommandKind::FullPacket, EDemoCommands::DemFullPacket),
            (CommandKind::SaveGame, EDemoCommands::DemSaveGame),
            (CommandKind::SpawnGroups, EDemoCommands::DemSpawnGroups),
            (CommandKind::AnimationData, EDemoCommands::DemAnimationData),
            (
                CommandKind::AnimationHeader,
                EDemoCommands::DemAnimationHeader,
            ),
            (CommandKind::Recovery, EDemoCommands::DemRecovery),
        ];
        assert_eq!(expected.map(|(kind, _)| kind), CommandKind::KNOWN);
        for (kind, valve_kind) in expected {
            assert_eq!(i32::try_from(kind.id())?, valve_kind as i32, "{kind}");
            assert_eq!(CommandKind::from_id(valve_kind as u32), kind, "{kind}");
        }
        assert_eq!(
            CommandKind::from_id(EDemoCommands::DemMax as u32),
            CommandKind::Unknown(19)
        );
        assert_eq!(EDemoCommands::DemIsCompressed as u32, COMPRESSED_FLAG);
        Ok(())
    }
}
