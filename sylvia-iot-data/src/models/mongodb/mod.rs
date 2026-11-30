//! MongoDB model implementation.

use jiff::Timestamp;
use mongodb::{
    bson::DateTime,
    error::{Error, ErrorKind, WriteFailure},
};

use sylvia_iot_corelib::timestamp;

pub mod application_dldata;
pub mod application_uldata;
pub mod conn;
pub mod coremgr_opdata;
pub mod network_dldata;
pub mod network_uldata;

/// To convert the time to the BSON date time. bson only supports jiff 0.2, so convert with
/// milliseconds.
pub(crate) fn to_bson_time(time: &Timestamp) -> DateTime {
    DateTime::from_millis(time.as_millisecond())
}

/// To convert the BSON date time to the time.
pub(crate) fn from_bson_time(time: &DateTime) -> Timestamp {
    timestamp::from_millis(time.timestamp_millis())
}

/// To check if the error is the duplicate key error.
pub(crate) fn is_dup_key(e: &Error) -> bool {
    matches!(e.kind.as_ref(), ErrorKind::Write(WriteFailure::WriteError(err)) if err.code == 11000)
}
