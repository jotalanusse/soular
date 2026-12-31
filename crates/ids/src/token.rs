/// Valve's hash of a name (`CUtlStringToken`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
pub struct StringToken(pub u32);

impl StringToken {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "MurmurHash2 starts from the length modulo 2^32"
    )]
    pub const fn from_name(name: &str) -> Self {
        const MULTIPLIER: u32 = 0x5bd1_e995;
        const SEED: u32 = 0x3141_5926;

        let bytes = name.as_bytes();
        let mut hash = SEED ^ bytes.len() as u32;
        let mut offset = 0;
        while bytes.len() - offset >= 4 {
            let block = u32::from_le_bytes([
                bytes[offset].to_ascii_lowercase(),
                bytes[offset + 1].to_ascii_lowercase(),
                bytes[offset + 2].to_ascii_lowercase(),
                bytes[offset + 3].to_ascii_lowercase(),
            ])
            .wrapping_mul(MULTIPLIER);
            let block = (block ^ (block >> 24)).wrapping_mul(MULTIPLIER);
            hash = hash.wrapping_mul(MULTIPLIER) ^ block;
            offset += 4;
        }

        let mut tail = [0; 4];
        let mut index = 0;
        while offset + index < bytes.len() {
            tail[index] = bytes[offset + index].to_ascii_lowercase();
            index += 1;
        }
        if index > 0 {
            hash = (hash ^ u32::from_le_bytes(tail)).wrapping_mul(MULTIPLIER);
        }
        hash = (hash ^ (hash >> 13)).wrapping_mul(MULTIPLIER);
        Self(hash ^ (hash >> 15))
    }
}

display_as_number! {
    StringToken,
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIV_WEAPON: StringToken = StringToken::from_name("citadel_weapon_shiv_set");

    #[test]
    fn names_hash_to_the_ids_an_independent_catalog_records() {
        assert_eq!(SHIV_WEAPON, StringToken(3_121_968_594));
        assert_eq!(
            StringToken::from_name("citadel_weapon_artist_set"),
            StringToken(2_482_363_834)
        );
    }

    #[test]
    fn names_that_differ_only_in_case_hash_alike() {
        assert_eq!(
            StringToken::from_name("Citadel_Weapon_Shiv_Set"),
            SHIV_WEAPON
        );
        assert_eq!(
            StringToken::from_name("CITADEL_WEAPON_ARTIST_SET"),
            StringToken(2_482_363_834)
        );
    }
}
