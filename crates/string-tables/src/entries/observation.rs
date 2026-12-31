use soular_bitstream::BITS_PER_BYTE;

use crate::observer::{
    StringTableBitSpan, StringTableBufferId, StringTableKeySource, StringTableObservation,
    StringTableObserver, StringTableRowId, StringTableSpanKind, StringTableValueSource,
};

pub(super) struct EntryObserver<'observer, Observer> {
    pub(super) observer: &'observer mut Observer,
    pub(super) row: StringTableRowId,
    pub(super) buffer: StringTableBufferId,
}

impl<Observer: StringTableObserver> EntryObserver<'_, Observer> {
    pub(super) fn span(&mut self, range: std::ops::Range<usize>, kind: StringTableSpanKind) {
        if Observer::IS_ENABLED {
            self.observer.observe(StringTableObservation::Span {
                span: self.bit_span(range),
                row: Some(self.row),
                kind,
            });
        }
    }

    pub(super) fn bit_span(&self, range: std::ops::Range<usize>) -> StringTableBitSpan {
        StringTableBitSpan {
            buffer: self.buffer,
            start_bits: range.start,
            end_bits: range.end,
        }
    }

    pub(super) fn key(&mut self, source: StringTableKeySource, key: Option<&str>) {
        if Observer::IS_ENABLED {
            self.observer.observe(StringTableObservation::Key {
                row: self.row,
                source,
                key,
            });
        }
    }

    pub(super) fn value(&mut self, source: StringTableValueSource, value: Option<&[u8]>) {
        if Observer::IS_ENABLED {
            self.observer.observe(StringTableObservation::Value {
                row: self.row,
                source,
                value,
            });
        }
    }

    pub(super) fn decompressed(
        &mut self,
        encoded: &[u8],
        bytes: &[u8],
        source: StringTableBitSpan,
    ) -> StringTableBufferId {
        let buffer = StringTableBufferId::Value(self.row.row_index);
        if Observer::IS_ENABLED {
            self.observer.observe(StringTableObservation::Decompressed {
                buffer,
                bytes,
                encoded,
                source,
            });
            self.observer.observe(StringTableObservation::Span {
                span: StringTableBitSpan {
                    buffer,
                    start_bits: 0,
                    end_bits: bytes.len() * BITS_PER_BYTE,
                },
                row: Some(self.row),
                kind: StringTableSpanKind::DecodedValue,
            });
        }
        buffer
    }
}
