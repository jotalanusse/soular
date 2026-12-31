#!/usr/bin/env bash
set -euo pipefail

cargo test --locked -p soular-app -- \
    artwork:: \
    replay::player_portrait::tests:: \
    every_build_resolves_shop_artwork_hud_tiers_and_inventory_notifications \
    most_played_hero_stays_centered \
    app::tests::about_ \
    about::system::tests:: \
    updates:: \
    about::update:: \
    about::changelog:: \
    database::preferences:: \
    toast::tests:: \
    settings::tests:: \
    migration_backs_up_the_previous_schema_and_preserves_user_choices \
    shutdown_drains_history_preferences_and_account_link_writes \
    --test-threads=2
