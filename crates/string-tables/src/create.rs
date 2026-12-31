use soular_protos::{DecodeError, MessageFields, MessageLayout, ProtoSet, decode, with_proto_set};

use crate::entries::fixed_value_size_bytes;
use crate::{
    EntryProblem, StringTableLimitKind, StringTableLimits, ValueLayout, ValueSizeEncoding,
};

const COMPRESSED_VALUES_FLAG: u32 = 1;

pub(crate) struct CreateTable {
    pub layout: &'static MessageLayout,
    pub name: String,
    pub entry_count: Option<i32>,
    pub fixed_size_bits: Option<i32>,
    pub has_varint_bitcounts: bool,
    pub may_compress_values: bool,
    pub is_compressed: bool,
    pub data: Vec<u8>,
}

impl CreateTable {
    pub(crate) fn decode(proto_set: ProtoSet, body: &[u8]) -> Result<Self, DecodeError> {
        with_proto_set!(proto_set, protos => {
            let message = decode::<protos::CsvcMsgCreateStringTable>(body)?;
            let flags = message.flags.unwrap_or_default().cast_unsigned();
            Ok(Self {
                layout: message.layout(),
                name: message.name.unwrap_or_default(),
                entry_count: message.num_entries,
                fixed_size_bits: message.user_data_fixed_size.unwrap_or_default()
                    .then_some(message.user_data_size_bits.unwrap_or_default()),
                has_varint_bitcounts: message.using_varint_bitcounts.unwrap_or_default(),
                may_compress_values: flags & COMPRESSED_VALUES_FLAG != 0,
                is_compressed: message.data_compressed.unwrap_or_default(),
                data: message.string_data.unwrap_or_default(),
            })
        })
    }

    pub(crate) fn value_layout(
        &self,
        limits: &StringTableLimits,
    ) -> Result<ValueLayout, EntryProblem> {
        let Some(declared_size_bits) = self.fixed_size_bits else {
            let size_encoding = if self.has_varint_bitcounts {
                ValueSizeEncoding::Ubitvar
            } else {
                ValueSizeEncoding::SeventeenBits
            };
            return Ok(ValueLayout::Variable {
                size_encoding,
                may_be_compressed: self.may_compress_values,
            });
        };
        let size_bits =
            u32::try_from(declared_size_bits).map_err(|_| EntryProblem::InvalidFixedValueSize {
                size_bits: declared_size_bits,
            })?;
        let size_bytes = fixed_value_size_bytes(size_bits);
        if size_bytes > limits.max_value_size_bytes {
            return Err(EntryProblem::LimitExceeded {
                kind: StringTableLimitKind::ValueSize,
                value: size_bytes,
                limit: limits.max_value_size_bytes,
            });
        }
        Ok(ValueLayout::Fixed { size_bits })
    }
}

#[cfg(test)]
mod tests {
    use prost::Message;
    use soular_test_support::TestResult;

    use super::*;

    #[test]
    fn creation_preserves_the_selected_layout_and_both_compression_flags() -> TestResult {
        for set in ProtoSet::ALL {
            let body = with_proto_set!(set, protos => protos::CsvcMsgCreateStringTable {
                name: Some("names".into()),
                num_entries: Some(3),
                flags: Some(1),
                string_data: Some(vec![1, 2, 3]),
                data_compressed: Some(true),
                using_varint_bitcounts: Some(true),
                ..Default::default()
            }.encode_to_vec());
            let table = CreateTable::decode(set, &body)?;
            let expected = set
                .message_type("CSVCMsg_CreateStringTable")
                .ok_or("missing creation layout")?;
            assert!(
                table
                    .layout
                    .fields
                    .iter()
                    .map(|f| (f.number, f.name))
                    .eq(expected.layout.fields.iter().map(|f| (f.number, f.name))),
                "{set:?}"
            );
            assert_eq!(table.name, "names");
            assert_eq!(table.entry_count, Some(3));
            assert_eq!(table.data, [1, 2, 3]);
            assert!(table.is_compressed && table.may_compress_values && table.has_varint_bitcounts);
        }
        Ok(())
    }
}
