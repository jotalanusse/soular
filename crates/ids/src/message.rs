#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
pub struct MessageId(pub u32);

/// Numbers can vary between demos; event names remain stable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
pub struct LegacyEventId(pub i32);

display_as_number! {
    LegacyEventId,
    MessageId,
}
