use crate::address::{Address, POINTER_SIZE_BYTES};
use crate::error::{SchemaBuilderError, SchemaBuilderLimitKind, ValveData};

pub(crate) const MAX_STRING_SIZE_BYTES: usize = 512;

pub(crate) trait ProcessMemory {
    fn read(&self, address: Address, bytes: &mut [u8]) -> bool;

    fn read_c_string(&self, address: Address) -> Option<String>;

    fn bytes<const SIZE: usize>(
        &self,
        address: Address,
        data: ValveData,
    ) -> Result<[u8; SIZE], SchemaBuilderError> {
        let mut bytes = [0; SIZE];
        if self.read(address, &mut bytes) {
            Ok(bytes)
        } else {
            Err(SchemaBuilderError::UnexpectedData { data, address })
        }
    }

    fn word(&self, address: Address, data: ValveData) -> Result<usize, SchemaBuilderError> {
        Ok(usize::from_le_bytes(
            self.bytes::<POINTER_SIZE_BYTES>(address, data)?,
        ))
    }

    fn pointer(&self, address: Address, data: ValveData) -> Result<Address, SchemaBuilderError> {
        self.word(address, data).map(Address)
    }

    fn i32(&self, address: Address, data: ValveData) -> Result<i32, SchemaBuilderError> {
        Ok(i32::from_le_bytes(self.bytes::<4>(address, data)?))
    }

    fn region(
        &self,
        address: Address,
        size_bytes: usize,
        data: ValveData,
    ) -> Result<Vec<u8>, SchemaBuilderError> {
        let mut bytes = vec![0; size_bytes];
        if self.read(address, &mut bytes) {
            Ok(bytes)
        } else {
            Err(SchemaBuilderError::UnexpectedData { data, address })
        }
    }

    fn c_string(&self, address: Address, data: ValveData) -> Result<String, SchemaBuilderError> {
        self.read_c_string(address)
            .ok_or(SchemaBuilderError::UnexpectedData { data, address })
    }

    fn optional_c_string(
        &self,
        address: Address,
        data: ValveData,
    ) -> Result<Option<String>, SchemaBuilderError> {
        if address.is_null() {
            return Ok(None);
        }
        self.c_string(address, data).map(Some)
    }

    fn named(
        &self,
        address: Address,
        data: ValveData,
    ) -> Result<Option<String>, SchemaBuilderError> {
        let name = self.pointer(address, data)?;
        self.optional_c_string(name, data)
    }

    fn pointer_list(
        &self,
        count_address: Address,
        kind: SchemaBuilderLimitKind,
        limit: usize,
        data: ValveData,
    ) -> Result<Vec<Address>, SchemaBuilderError> {
        let pointer_count = usize::try_from(self.i32(count_address, data)?).map_err(|_| {
            SchemaBuilderError::UnexpectedData {
                data,
                address: count_address,
            }
        })?;
        if pointer_count > limit {
            return Err(SchemaBuilderError::LimitExceeded {
                kind,
                value: pointer_count,
                limit,
            });
        }
        if pointer_count == 0 {
            return Ok(Vec::new());
        }
        let array_address = count_address.checked_add(POINTER_SIZE_BYTES).ok_or(
            SchemaBuilderError::UnexpectedData {
                data,
                address: count_address,
            },
        )?;
        let array = self.pointer(array_address, data)?;
        let unexpected = || SchemaBuilderError::UnexpectedData {
            data,
            address: array,
        };
        (0..pointer_count)
            .map(|index| {
                let entry = index
                    .checked_mul(POINTER_SIZE_BYTES)
                    .and_then(|offset_bytes| array.checked_add(offset_bytes))
                    .ok_or_else(unexpected)?;
                let pointer = self.pointer(entry, data)?;
                if pointer.is_null() {
                    return Err(unexpected());
                }
                Ok(pointer)
            })
            .collect()
    }
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct SyntheticMemory {
    bytes: std::collections::HashMap<usize, u8>,
    strings: std::collections::HashMap<usize, String>,
}

#[cfg(test)]
impl SyntheticMemory {
    pub(crate) fn set_word(&mut self, address: usize, value: usize) {
        self.set_bytes(address, &value.to_le_bytes());
    }

    pub(crate) fn set_bytes(&mut self, address: usize, bytes: &[u8]) {
        for (position, byte) in (address..=usize::MAX).zip(bytes) {
            self.bytes.insert(position, *byte);
        }
    }

    pub(crate) fn set_string(&mut self, address: usize, text: &str) {
        self.strings.insert(address, text.to_owned());
    }
}

#[cfg(test)]
impl ProcessMemory for SyntheticMemory {
    fn read(&self, address: Address, bytes: &mut [u8]) -> bool {
        let Some(end) = address.0.checked_add(bytes.len()) else {
            return false;
        };
        for (position, byte) in (address.0..end).zip(bytes) {
            *byte = self.bytes.get(&position).copied().unwrap_or(0);
        }
        true
    }

    fn read_c_string(&self, address: Address) -> Option<String> {
        self.strings
            .get(&address.0)
            .filter(|text| text.len() <= MAX_STRING_SIZE_BYTES)
            .cloned()
    }
}

pub(crate) fn word_at(bytes: &[u8], offset_bytes: usize) -> usize {
    offset_bytes
        .checked_add(POINTER_SIZE_BYTES)
        .and_then(|end| bytes.get(offset_bytes..end))
        .and_then(|word| word.try_into().ok())
        .map_or(0, usize::from_le_bytes)
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;

    const COUNT_ADDRESS: usize = 0x1000;
    const ARRAY_ADDRESS: usize = 0x2000;

    fn list(entries: &[usize]) -> SyntheticMemory {
        let mut memory = SyntheticMemory::default();
        memory.set_bytes(
            COUNT_ADDRESS,
            &i32::try_from(entries.len()).unwrap().to_le_bytes(),
        );
        memory.set_word(COUNT_ADDRESS + POINTER_SIZE_BYTES, ARRAY_ADDRESS);
        for (index, entry) in entries.iter().enumerate() {
            memory.set_word(ARRAY_ADDRESS + index * POINTER_SIZE_BYTES, *entry);
        }
        memory
    }

    fn read_list(
        memory: &SyntheticMemory,
        limit: usize,
    ) -> Result<Vec<Address>, SchemaBuilderError> {
        memory.pointer_list(
            Address(COUNT_ADDRESS),
            SchemaBuilderLimitKind::Fields,
            limit,
            ValveData::ClassInfo,
        )
    }

    #[test]
    fn a_pointer_list_reads_every_entry() -> TestResult {
        let memory = list(&[0x10, 0x20, 0x30]);
        assert_eq!(
            read_list(&memory, 3)?,
            [Address(0x10), Address(0x20), Address(0x30)]
        );
        Ok(())
    }

    #[test]
    fn a_pointer_list_over_its_limit_is_refused() {
        let memory = list(&[0x10, 0x20, 0x30]);
        assert!(matches!(
            read_list(&memory, 2),
            Err(SchemaBuilderError::LimitExceeded {
                kind: SchemaBuilderLimitKind::Fields,
                value: 3,
                limit: 2,
            })
        ));
    }

    #[test]
    fn a_pointer_list_with_a_null_entry_is_unexpected_data() {
        let memory = list(&[0x10, 0, 0x30]);
        assert!(matches!(
            read_list(&memory, 3),
            Err(SchemaBuilderError::UnexpectedData {
                address: Address(ARRAY_ADDRESS),
                ..
            })
        ));
    }

    #[test]
    fn a_pointer_list_with_a_negative_count_is_unexpected_data() {
        let mut memory = list(&[]);
        memory.set_bytes(COUNT_ADDRESS, &(-1_i32).to_le_bytes());
        assert!(matches!(
            read_list(&memory, 3),
            Err(SchemaBuilderError::UnexpectedData {
                address: Address(COUNT_ADDRESS),
                ..
            })
        ));
    }

    #[test]
    fn a_pointer_list_at_the_top_of_the_address_space_is_unexpected_data() {
        let count_address = usize::MAX - 3;
        let mut memory = SyntheticMemory::default();
        memory.set_bytes(count_address, &1_i32.to_le_bytes());
        assert!(matches!(
            memory.pointer_list(
                Address(count_address),
                SchemaBuilderLimitKind::Fields,
                3,
                ValveData::ClassInfo,
            ),
            Err(SchemaBuilderError::UnexpectedData {
                address: Address(address),
                ..
            }) if address == count_address
        ));
    }

    #[test]
    fn a_read_past_the_top_of_the_address_space_is_unexpected_data() {
        let memory = SyntheticMemory::default();
        assert!(matches!(
            memory.bytes::<1>(
                Address(usize::MAX - 3) + POINTER_SIZE_BYTES,
                ValveData::FieldInfo
            ),
            Err(SchemaBuilderError::UnexpectedData { .. })
        ));
    }

    #[test]
    fn a_null_optional_string_is_none_and_a_missing_one_is_unexpected_data() -> TestResult {
        let mut memory = SyntheticMemory::default();
        memory.set_string(0x40, "m_iHealth");
        assert_eq!(
            memory.optional_c_string(Address::NULL, ValveData::FieldInfo)?,
            None
        );
        assert_eq!(
            memory.optional_c_string(Address(0x40), ValveData::FieldInfo)?,
            Some("m_iHealth".to_owned())
        );
        assert!(
            memory
                .c_string(Address(0x80), ValveData::FieldInfo)
                .is_err()
        );
        Ok(())
    }
}
