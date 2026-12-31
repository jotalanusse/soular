mod entity;
mod ledger;
mod reader;
mod snapshot;
mod state;
mod string_table;
mod types;
mod wire;

pub use ledger::{AuditBatch, AuditLedger};
pub use types::{
    AuditBaselineOrigin, AuditBuffer, AuditBufferId, AuditBufferKey, AuditBufferKind,
    AuditDiagnostic, AuditDiagnosticKind, AuditError, AuditLimitKind, AuditLimits,
    AuditPhysicalSource, AuditReference, AuditReferenceKind, AuditRegion, AuditRegionKind,
    AuditSourceLink, AuditSourceRange, AuditStatus, AuditTransform, AuditUnqualifiedReason,
    AuditValueKind, InvalidObservationKind,
};

pub use reader::{AuditOptions, AuditReadError, AuditReader};

pub(crate) use ledger::AuditCheckpoint;

#[cfg(test)]
trait AuditObserver {
    fn observe_entity(
        &mut self,
        source: AuditBufferKey,
        observation: &soular_demo::entities::EntityObservation<'_>,
    );
}
