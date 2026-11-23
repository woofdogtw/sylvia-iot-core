//! Time libraries.

use jiff::Timestamp;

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
