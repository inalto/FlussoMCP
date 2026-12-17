//! Small shared helpers: ids, timestamps, base64 serde.

use chrono::{DateTime, SecondsFormat, SubsecRound, Utc};

use crate::error::{CoreError, Result};

/// All timestamps are UTC, serialized as RFC 3339 with millisecond precision and a `Z` suffix
/// (e.g. `2026-12-17T10:00:00.000Z`), which also sorts correctly as text in SQLite.
pub type Timestamp = DateTime<Utc>;

/// Current time truncated to milliseconds (so a value survives a DB round trip unchanged).
pub fn now() -> Timestamp {
    Utc::now().trunc_subsecs(3)
}

/// New UUID v7 (time ordered) as a lowercase hyphenated string.
pub fn new_id() -> String {
    uuid::Uuid::now_v7().to_string()
}

/// Canonical text form used in the database.
pub fn ts_to_sql(ts: &Timestamp) -> String {
    ts.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// Parses an RFC 3339 timestamp (any offset) into UTC.
pub fn ts_from_sql(s: &str) -> Result<Timestamp> {
    DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&Utc).trunc_subsecs(3))
        .map_err(|e| CoreError::InvalidInput(format!("invalid timestamp '{s}': {e}")))
}

/// `serde(with = "flusso_core::util::b64")` for `Vec<u8>` fields carried as standard base64.
pub mod b64 {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let s = String::deserialize(d)?;
        STANDARD.decode(s.as_bytes()).map_err(serde::de::Error::custom)
    }
}

/// Encodes bytes as standard base64.
pub fn b64_encode(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Decodes standard base64.
pub fn b64_decode(s: &str) -> Result<Vec<u8>> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(s.as_bytes())
        .map_err(|e| CoreError::InvalidInput(format!("invalid base64: {e}")))
}

/// Implements `as_str`, `Display` and `FromStr` for a fieldless enum using the same
/// snake_case names as its serde representation.
macro_rules! str_enum {
    ($ty:ident { $($variant:ident => $name:literal),+ $(,)? }) => {
        impl $ty {
            /// Stable string form (same as the JSON / database value).
            pub const fn as_str(&self) -> &'static str {
                match self { $(Self::$variant => $name),+ }
            }
            /// Every variant, in declaration order.
            pub const ALL: &'static [$ty] = &[$(Self::$variant),+];
        }
        impl ::std::fmt::Display for $ty {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
        impl ::std::str::FromStr for $ty {
            type Err = $crate::error::CoreError;
            fn from_str(s: &str) -> ::std::result::Result<Self, Self::Err> {
                match s {
                    $($name => Ok(Self::$variant),)+
                    other => Err($crate::error::CoreError::InvalidInput(format!(
                        concat!("invalid ", stringify!($ty), " '{}'"), other
                    ))),
                }
            }
        }
    };
}
pub(crate) use str_enum;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_round_trip() {
        let t = now();
        let s = ts_to_sql(&t);
        assert!(s.ends_with('Z'));
        assert_eq!(ts_from_sql(&s).unwrap(), t);
        // serde form matches the DB form
        let json = serde_json::to_string(&t).unwrap();
        assert_eq!(json, format!("\"{s}\""));
    }

    #[test]
    fn ids_are_v7_and_ordered() {
        let a = new_id();
        let b = new_id();
        assert_eq!(a.len(), 36);
        assert!(a < b || a[..8] == b[..8]);
        assert_eq!(uuid::Uuid::parse_str(&a).unwrap().get_version_num(), 7);
    }
}
