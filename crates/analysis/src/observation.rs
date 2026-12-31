use crate::GameTick;

/// One published change for a [player](crate::Player) or [objective](crate::EntityInstance).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Observation<Subject> {
    /// The first tick at which the replay supplies the evidence for this change.
    pub tick: GameTick,
    /// The player credited or the entity observed at this tick.
    pub subject: Subject,
    /// The increment to add to a running total. A single publication can carry several credits.
    pub amount: u32,
}
