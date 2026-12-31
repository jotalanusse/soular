pub const PLAYER_PAWN_CLASS_NAME: &str = "CCitadelPlayerPawn";
pub const PLAYER_CONTROLLER_CLASS_NAME: &str = "CCitadelPlayerController";
pub const PLAYER_CLASS_NAMES: [&str; 2] = [PLAYER_PAWN_CLASS_NAME, PLAYER_CONTROLLER_CLASS_NAME];

pub const BENCH_EVENT_TYPES: [&str; 9] = [
    "CSVCMsg_ServerInfo",
    "CNETMsg_Tick",
    "CCitadelUserMsg_ChatMsg",
    "CCitadelUserMessage_Damage",
    "CCitadelUserMsg_HeroKilled",
    "CCitadelUserMsg_CurrencyChanged",
    "CCitadelUserMessage_ItemPurchaseNotification",
    "CCitadelUserMsg_PostMatchDetails",
    "CMsgSource1LegacyGameEvent",
];
