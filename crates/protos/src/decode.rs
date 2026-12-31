use std::fmt;

use crate::initialization::{InitializationProblem, validate_initialization};
use crate::layout::MessageLayout;
#[cfg(feature = "observe")]
use crate::observation::FieldObserver;

#[derive(Clone, Copy)]
pub struct MessageType {
    pub layout: &'static MessageLayout,
    #[doc(hidden)]
    pub decode_message: DecodeMessage,
}

impl MessageType {
    /// Allocates the concrete generated message and borrows its fields through the visitor API.
    pub fn decode(&self, body: &[u8]) -> Result<Box<dyn MessageFields>, DecodeError> {
        (self.decode_message)(body)
    }
}

impl fmt::Debug for MessageType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MessageType")
            .field("layout", &self.layout)
            .finish_non_exhaustive()
    }
}

pub trait MessageFields: Send + Sync {
    fn layout(&self) -> &'static MessageLayout;

    /// Visits every declared field, including absent fields and unselected oneof alternatives.
    #[cfg(feature = "observe")]
    fn observe_fields(&self, observer: &mut dyn FieldObserver);
}

pub trait ProtobufMessage: prost::Message + Default {
    fn message_layout() -> &'static MessageLayout;

    /// Visits every declared field, including absent fields and unselected oneof alternatives.
    #[cfg(feature = "observe")]
    fn observe_fields(&self, observer: &mut dyn FieldObserver);
}

impl<M: ProtobufMessage> MessageFields for M {
    fn layout(&self) -> &'static MessageLayout {
        M::message_layout()
    }

    #[cfg(feature = "observe")]
    fn observe_fields(&self, observer: &mut dyn FieldObserver) {
        ProtobufMessage::observe_fields(self, observer);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DecodeError {
    #[error(
        "message {message_id} has an unqualified {} association",
        association.as_str()
    )]
    UnqualifiedMessage {
        message_id: soular_ids::MessageId,
        association: crate::MessageAssociation,
    },
    #[error(transparent)]
    Protobuf(#[from] ProtobufError),
    #[error("the message fails the initialization check")]
    Initialization {
        /// The error that caused it.
        #[from]
        source: InitializationProblem,
    },
    #[error("protobuf length is {size_bytes} bytes, with {remaining_bytes} bytes remaining")]
    LengthPastEnd {
        size_bytes: usize,
        remaining_bytes: usize,
    },
}

impl From<prost::DecodeError> for DecodeError {
    fn from(source: prost::DecodeError) -> Self {
        Self::Protobuf(ProtobufError(source))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ProtobufError(pub(crate) prost::DecodeError);

type DecodeMessage = fn(&[u8]) -> Result<Box<dyn MessageFields>, DecodeError>;

pub fn decode<M: ProtobufMessage>(body: &[u8]) -> Result<M, DecodeError> {
    validate_initialization(M::message_layout(), body)?;
    M::decode(body).map_err(DecodeError::from)
}

/// Decodes a body that starts with its own varint length, the way `CDemoSendTables`
/// stores its serializers. Bytes after the message are ignored.
pub fn decode_length_delimited<M: ProtobufMessage>(body: &[u8]) -> Result<M, DecodeError> {
    let layout = M::message_layout();
    if layout.has_required_fields {
        let mut remaining = body;
        let size_bytes =
            prost::decode_length_delimiter(&mut remaining).map_err(DecodeError::from)?;
        let message = remaining
            .get(..size_bytes)
            .ok_or(DecodeError::LengthPastEnd {
                size_bytes,
                remaining_bytes: remaining.len(),
            })?;
        validate_initialization(layout, message)?;
    }
    M::decode_length_delimited(body).map_err(DecodeError::from)
}

#[doc(hidden)]
pub fn decode_type<M: ProtobufMessage + 'static>(
    body: &[u8],
) -> Result<Box<dyn MessageFields>, DecodeError> {
    decode::<M>(body).map(|message| Box::new(message) as Box<dyn MessageFields>)
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;
    use crate::{CDemoFileHeader, ProtoSet};

    #[test]
    fn required_header_stamp_is_checked_without_a_value_policy() -> TestResult {
        assert!(
            matches!(decode::<CDemoFileHeader>(&[]), Err(DecodeError::Initialization { source: InitializationProblem::MissingRequiredField { field_numbers, .. } }) if field_numbers == [1])
        );
        let header = decode::<CDemoFileHeader>(&[10, 0])?;
        assert_eq!(header.demo_file_stamp, "");
        for set in ProtoSet::ALL {
            let header = set
                .message_type("CDemoFileHeader")
                .ok_or("missing header message type")?;
            assert!(matches!(
                header.decode(&[]),
                Err(DecodeError::Initialization { .. })
            ));
            assert!(header.decode(&[10, 0]).is_ok());
        }
        Ok(())
    }

    #[test]
    fn decode_errors_print_each_cause_once() -> TestResult {
        let uninitialized = decode::<CDemoFileHeader>(&[]).unwrap_err();
        assert_eq!(
            uninitialized.to_string(),
            "the message fails the initialization check"
        );
        assert_eq!(
            std::error::Error::source(&uninitialized)
                .ok_or("no source")?
                .to_string(),
            "required field CDemoFileHeader.demo_file_stamp is missing"
        );
        let undecodable = decode::<CDemoFileHeader>(&[10, 1, 0xff]).unwrap_err();
        assert!(matches!(undecodable, DecodeError::Protobuf(_)));
        assert!(
            std::error::Error::source(&undecodable).is_none(),
            "prost's message is printed, not also returned as a source"
        );
        Ok(())
    }

    #[test]
    fn length_delimited_initialization_is_limited_to_the_declared_body() {
        assert!(matches!(
            decode_length_delimited::<CDemoFileHeader>(&[0, 10, 0]),
            Err(DecodeError::Initialization { .. })
        ));
        assert!(decode_length_delimited::<CDemoFileHeader>(&[2, 10, 0, 255]).is_ok());
        assert!(matches!(
            decode_length_delimited::<CDemoFileHeader>(&[3, 10, 0]),
            Err(DecodeError::LengthPastEnd {
                size_bytes: 3,
                remaining_bytes: 2
            })
        ));
    }
}
