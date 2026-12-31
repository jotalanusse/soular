use soular_types::{v6736, v6821};

#[test]
fn enum_constants_hold_the_values_of_the_dumps() {
    assert_eq!(v6821::EAbilitySlots_t::ESlot_Weapon_Melee.0, 22);
    assert_eq!(
        v6821::CCitadel_Ability_Baba_BubblingBrew__EState::Exploding.0,
        3
    );
}

#[test]
fn a_negative_value_in_an_unsigned_enum_is_stored_as_its_unsigned_bits() {
    assert_eq!(v6821::EAbilitySlots_t::ESlot_Invalid.0, u16::MAX);
}

#[test]
fn each_type_set_keeps_its_own_numbering_of_a_renumbered_enum() {
    assert_eq!(v6736::EModifierState::MODIFIER_STATE_ZIPLINE_INTRO.0, 106);
    assert_eq!(v6821::EModifierState::MODIFIER_STATE_ZIPLINE_INTRO.0, 107);
}

#[test]
fn wrapper_types_hold_the_number_type_of_the_dumps() {
    let game_time: f32 = v6821::GameTime_t(12.5).0;
    let game_tick: i32 = v6821::GameTick_t(-1).0;
    assert_eq!((game_time, game_tick), (12.5, -1));
}
