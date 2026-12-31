diesel::table! {
    application_settings (id) {
        id -> Text,
        singleton -> Integer,
        active_profile_id -> Text,
        sidebar_collapsed -> Bool,
        performance_range_seconds -> Integer,
        mute_update_dialog -> Bool,
        skipped_update_version -> Nullable<Text>,
        created_at -> BigInt,
        updated_at -> BigInt,
        deleted_at -> Nullable<BigInt>,
    }
}

diesel::table! {
    profiles (id) {
        id -> Text,
        player_id -> Nullable<Text>,
        label -> Text,
        created_at -> BigInt,
        updated_at -> BigInt,
        deleted_at -> Nullable<BigInt>,
    }
}

diesel::table! {
    profile_settings (id) {
        id -> Text,
        profile_id -> Text,
        save_match_history -> Bool,
        discover_replays -> Bool,
        process_directories -> Bool,
        backfill_matches -> Bool,
        created_at -> BigInt,
        updated_at -> BigInt,
        deleted_at -> Nullable<BigInt>,
    }
}
