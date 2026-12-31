use std::fmt;
use std::num::NonZeroU64;
use std::str::FromStr;

/// A Steam app, such as Deadlock's `1422450`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AppId(pub u32);

/// A Steam depot, such as `1422452` for Deadlock's Windows libraries. Stored as the
/// decimal string the manifests hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DepotId(pub u32);

impl FromStr for DepotId {
    type Err = InvalidDepotId;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        u32::try_from(parse_id(text)?.get())
            .map(Self)
            .map_err(|_| InvalidDepotId {
                text: text.to_owned(),
            })
    }
}

/// A depot manifest, Steam's list of a depot's files at one build. Never zero;
/// shown and stored as the decimal string the manifests hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DepotManifestId(NonZeroU64);

impl DepotManifestId {
    pub const fn new(id: NonZeroU64) -> Self {
        Self(id)
    }

    pub const fn get(self) -> u64 {
        self.0.get()
    }
}

impl FromStr for DepotManifestId {
    type Err = InvalidDepotId;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        parse_id(text).map(Self)
    }
}

impl fmt::Display for DepotManifestId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// A depot or depot manifest id that is not a nonzero decimal number without a sign
/// or a leading zero.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidDepotId {
    pub text: String,
}

impl fmt::Display for InvalidDepotId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "`{}` is not a nonzero decimal id without a leading zero",
            self.text
        )
    }
}

impl std::error::Error for InvalidDepotId {}

display_as_number! {
    AppId,
    DepotId,
}

serde_as_decimal_string! {
    DepotId,
    DepotManifestId,
}

fn parse_id(text: &str) -> Result<NonZeroU64, InvalidDepotId> {
    let is_canonical = text.bytes().next().is_some_and(|byte| byte != b'0')
        && text.bytes().all(|byte| byte.is_ascii_digit());
    text.parse()
        .ok()
        .filter(|_| is_canonical)
        .ok_or_else(|| InvalidDepotId {
            text: text.to_owned(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_is_read_only_in_its_canonical_decimal_form() {
        assert_eq!(
            "9129133899016749745"
                .parse::<DepotManifestId>()
                .map(DepotManifestId::get),
            Ok(9_129_133_899_016_749_745)
        );
        assert_eq!("1422452".parse::<DepotId>(), Ok(DepotId(1_422_452)));
        for text in [
            "",
            "0",
            "0123",
            "+123",
            "-1",
            "12a",
            " 1",
            "18446744073709551616",
        ] {
            assert!(text.parse::<DepotManifestId>().is_err(), "{text}");
            assert!(text.parse::<DepotId>().is_err(), "{text}");
        }
        assert!("4294967296".parse::<DepotId>().is_err());
    }

    #[test]
    fn an_id_is_stored_as_its_decimal_string() -> Result<(), serde_json::Error> {
        let id: DepotManifestId = serde_json::from_str("\"756140601198168750\"")?;
        assert_eq!(serde_json::to_string(&id)?, "\"756140601198168750\"");
        assert!(serde_json::from_str::<DepotManifestId>("\"0756140601198168750\"").is_err());
        assert!(serde_json::from_str::<DepotManifestId>("756140601198168750").is_err());
        Ok(())
    }
}
