//! MongoDB model implementation.

use jiff::Timestamp;
use mongodb::bson::DateTime;

use sylvia_iot_corelib::timestamp;

pub mod application;
pub mod conn;
pub mod device;
pub mod device_route;
pub mod dldata_buffer;
pub mod member;
pub mod network;
pub mod network_route;
pub mod unit;
pub mod unit_invite;

/// To convert the time to the BSON date time. bson only supports jiff 0.2, so convert with
/// milliseconds.
pub(crate) fn to_bson_time(time: &Timestamp) -> DateTime {
    DateTime::from_millis(time.as_millisecond())
}

/// To convert the BSON date time to the time.
pub(crate) fn from_bson_time(time: &DateTime) -> Timestamp {
    timestamp::from_millis(time.timestamp_millis())
}
