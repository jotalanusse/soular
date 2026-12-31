use std::sync::Once;

pub(crate) static CATALOG: ArtworkFailure = ArtworkFailure::new("read_catalog");
pub(crate) static DECODE: ArtworkFailure = ArtworkFailure::new("decode");
pub(crate) static MARKER: ArtworkFailure = ArtworkFailure::new("prepare_marker");
pub(crate) static PORTRAIT: ArtworkFailure = ArtworkFailure::new("paint_portrait");
pub(crate) static SPRITE: ArtworkFailure = ArtworkFailure::new("paint_sprite");
pub(crate) static VECTOR: ArtworkFailure = ArtworkFailure::new("paint_vector");
pub(crate) static SURFACE: ArtworkFailure = ArtworkFailure::new("paint_surface");
pub(crate) static INITIAL: ArtworkFailure = ArtworkFailure::new("paint_initial");

pub(crate) struct ArtworkFailure {
    operation: &'static str,
    reported: Once,
}

impl ArtworkFailure {
    const fn new(operation: &'static str) -> Self {
        Self {
            operation,
            reported: Once::new(),
        }
    }

    #[cold]
    pub(crate) fn report(&self) {
        self.reported.call_once(|| {
            tracing::error!(
                event = "artwork.failed",
                operation = self.operation,
                "artwork operation failed, suppressing repeats for this operation"
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_paint_failures_are_bounded_per_operation() {
        let paint = ArtworkFailure::new("paint_sprite");
        let decode = ArtworkFailure::new("decode");
        let events = crate::logging::capture::events(|| {
            for _ in 0..1000 {
                paint.report();
                decode.report();
            }
        });
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["event"], "artwork.failed");
        assert_eq!(events[0]["operation"], "paint_sprite");
        assert_eq!(events[1]["operation"], "decode");
    }
}
