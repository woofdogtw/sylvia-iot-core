//! Time libraries.

use std::fmt;

use jiff::Timestamp;
use serde::Serializer;

/// To display the time with milliseconds precision.
struct Millis<'a>(&'a Timestamp);

/// To get the current time with milliseconds precision, which is the precision of stored times.
pub fn now_ms() -> Timestamp {
    from_millis(Timestamp::now().as_millisecond())
}

/// To convert milliseconds since the Unix epoch to time. Values out of the supported range are
/// clamped to [`Timestamp::MIN`] or [`Timestamp::MAX`].
pub fn from_millis(millis: i64) -> Timestamp {
    match Timestamp::from_millisecond(millis) {
        Err(_) => match millis < 0 {
            false => Timestamp::MAX,
            true => Timestamp::MIN,
        },
        Ok(time) => time,
    }
}

/// To serialize the time in RFC 3339 format with milliseconds precision, the same as
/// [`crate::strings::time_str`]. Use with `#[serde(serialize_with = "timestamp::serialize")]` to
/// write the time into the output without an intermediate string.
pub fn serialize<S: Serializer>(time: &Timestamp, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(&Millis(time))
}

impl fmt::Display for Millis<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:.3}", self.0)
    }
}
