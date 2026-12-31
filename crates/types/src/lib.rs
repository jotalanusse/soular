#[expect(
    clippy::allow_attributes,
    reason = "whether generated text trips a lint depends on the game data"
)]
#[allow(
    non_camel_case_types,
    non_upper_case_globals,
    clippy::unreadable_literal,
    clippy::upper_case_acronyms,
    reason = "generated from Valve's type dumps, with Valve's names"
)]
mod generated {
    include!(concat!(env!("OUT_DIR"), "/shared.rs"));
}

include!(concat!(env!("OUT_DIR"), "/sets.rs"));

/// The value of one of Valve's enum constants in every type set, such as
/// `type_set_constant!(EGameState::EGameState_GameInProgress)`, as a constant
/// expression. The build fails when a set lacks the constant or two sets give it
/// different values.
#[macro_export]
macro_rules! type_set_constant {
    ($type_name:ident :: $constant:ident) => {{
        let value = $crate::with_type_set!($crate::TypeSet::LATEST, types => types::$type_name::$constant.0);
        let mut position = 0;
        while position < $crate::TypeSet::ALL.len() {
            assert!(
                $crate::with_type_set!($crate::TypeSet::ALL[position], types => types::$type_name::$constant.0) == value,
                concat!("the type sets give ", stringify!($type_name), "::", stringify!($constant), " different values"),
            );
            position += 1;
        }
        value
    }};
}
