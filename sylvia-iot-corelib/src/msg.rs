//! Generic utilities of queue messages in JSON or Protobuf formats.

use jiff::Timestamp;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as DeError};
use serde_json::{Map, Value};

use crate::{strings, timestamp};

/// The format of queue messages.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Format {
    #[default]
    Json,
    Protobuf,
}

/// The content type of JSON messages. Messages without the content type are also JSON.
pub const JSON: &'static str = "application/json";
/// The content type of Protobuf messages.
pub const PROTOBUF: &'static str = "application/x-protobuf";

impl Format {
    /// To get the name used in APIs and configurations.
    pub fn as_str(&self) -> &'static str {
        match self {
            Format::Json => "json",
            Format::Protobuf => "protobuf",
        }
    }

    /// To parse the name used in APIs and configurations.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "json" => Some(Format::Json),
            "protobuf" => Some(Format::Protobuf),
            _ => None,
        }
    }

    /// To get the value of the Protobuf enum (`0` for JSON and `1` for Protobuf).
    pub fn as_i32(&self) -> i32 {
        match self {
            Format::Json => 0,
            Format::Protobuf => 1,
        }
    }

    /// To get the format of the Protobuf enum value. Unknown values are JSON.
    pub fn from_i32(value: i32) -> Self {
        match value {
            1 => Format::Protobuf,
            _ => Format::Json,
        }
    }

    /// To get the content type of sent messages. JSON messages have no content type.
    pub fn content_type(&self) -> Option<&'static str> {
        match self {
            Format::Json => None,
            Format::Protobuf => Some(PROTOBUF),
        }
    }

    /// To get the format of the received message. No content type means JSON. Returns `None` for
    /// unknown content types.
    pub fn from_content_type(content_type: Option<&str>) -> Option<Self> {
        match content_type {
            None | Some(JSON) => Some(Format::Json),
            Some(PROTOBUF) | Some("application/protobuf") => Some(Format::Protobuf),
            Some(_) => None,
        }
    }
}

impl Serialize for Format {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Format {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Format::from_name(name.as_str())
            .ok_or_else(|| D::Error::custom(format!("unknown format {}", name)))
    }
}

/// To convert an RFC 3339 time string to milliseconds. Returns 0 for invalid strings.
pub fn time_to_ms(time: &str) -> i64 {
    time.parse::<Timestamp>()
        .map(|t| t.as_millisecond())
        .unwrap_or(0)
}

/// To convert milliseconds to an RFC 3339 time string with milliseconds precision.
pub fn ms_to_time(millis: i64) -> String {
    strings::time_str(&timestamp::from_millis(millis))
}

/// To convert a JSON object to bytes.
pub fn json_to_bytes(value: &Map<String, Value>) -> Vec<u8> {
    serde_json::to_vec(value).unwrap_or_default()
}

/// To convert bytes to a JSON object.
pub fn bytes_to_json(bytes: &[u8]) -> Result<Map<String, Value>, String> {
    serde_json::from_slice::<Map<String, Value>>(bytes).map_err(|e| e.to_string())
}
