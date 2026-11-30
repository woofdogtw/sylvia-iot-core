//! Protobuf messages of application and network queues. The definitions are in
//! `proto/sylvia-iot-sdk.proto`.

pub use prost::Message;
use prost::Oneof;

pub use sylvia_iot_corelib::msg::{
    Format, JSON, PROTOBUF, bytes_to_json, json_to_bytes, ms_to_time, time_to_ms,
};

/// broker.application.[unit].[code].uldata
#[derive(Clone, Message, PartialEq)]
pub struct ApplicationUlData {
    #[prost(string, tag = "1")]
    pub data_id: String,
    #[prost(int64, tag = "2")]
    pub time: i64,
    #[prost(int64, tag = "3")]
    pub publish: i64,
    #[prost(string, tag = "4")]
    pub device_id: String,
    #[prost(string, tag = "5")]
    pub network_id: String,
    #[prost(string, tag = "6")]
    pub network_code: String,
    #[prost(string, tag = "7")]
    pub network_addr: String,
    #[prost(bool, tag = "8")]
    pub is_public: bool,
    #[prost(string, tag = "9")]
    pub profile: String,
    #[prost(bytes = "vec", tag = "10")]
    pub data: Vec<u8>,
    #[prost(bytes = "vec", optional, tag = "11")]
    pub extension: Option<Vec<u8>>,
}

/// broker.application.[unit].[code].dldata
#[derive(Clone, Message, PartialEq)]
pub struct ApplicationDlData {
    #[prost(string, tag = "1")]
    pub correlation_id: String,
    #[prost(string, optional, tag = "2")]
    pub device_id: Option<String>,
    #[prost(string, optional, tag = "3")]
    pub network_code: Option<String>,
    #[prost(string, optional, tag = "4")]
    pub network_addr: Option<String>,
    #[prost(bytes = "vec", tag = "5")]
    pub data: Vec<u8>,
    #[prost(bytes = "vec", optional, tag = "6")]
    pub extension: Option<Vec<u8>>,
}

/// broker.application.[unit].[code].dldata-resp
#[derive(Clone, Message, PartialEq)]
pub struct ApplicationDlDataResp {
    #[prost(string, tag = "1")]
    pub correlation_id: String,
    #[prost(string, optional, tag = "2")]
    pub data_id: Option<String>,
    #[prost(string, optional, tag = "3")]
    pub error: Option<String>,
    #[prost(string, optional, tag = "4")]
    pub message: Option<String>,
}

/// broker.application.[unit].[code].dldata-result and broker.network.[unit].[code].dldata-result
#[derive(Clone, Message, PartialEq)]
pub struct DlDataResult {
    #[prost(string, tag = "1")]
    pub data_id: String,
    #[prost(sint32, tag = "2")]
    pub status: i32,
    #[prost(string, optional, tag = "3")]
    pub message: Option<String>,
}

/// broker.network.[unit].[code].uldata
#[derive(Clone, Message, PartialEq)]
pub struct NetworkUlData {
    #[prost(int64, tag = "1")]
    pub time: i64,
    #[prost(string, tag = "2")]
    pub network_addr: String,
    #[prost(bytes = "vec", tag = "3")]
    pub data: Vec<u8>,
    #[prost(bytes = "vec", optional, tag = "4")]
    pub extension: Option<Vec<u8>>,
}

/// broker.network.[unit].[code].dldata
#[derive(Clone, Message, PartialEq)]
pub struct NetworkDlData {
    #[prost(string, tag = "1")]
    pub data_id: String,
    #[prost(int64, tag = "2")]
    pub publish: i64,
    #[prost(int64, tag = "3")]
    pub expires_in: i64,
    #[prost(string, tag = "4")]
    pub network_addr: String,
    #[prost(bytes = "vec", tag = "5")]
    pub data: Vec<u8>,
    #[prost(bytes = "vec", optional, tag = "6")]
    pub extension: Option<Vec<u8>>,
}

/// broker.network.[unit].[code].ctrl
#[derive(Clone, Message, PartialEq)]
pub struct NetworkCtrl {
    #[prost(int64, tag = "1")]
    pub time: i64,
    #[prost(oneof = "NetworkCtrlOp", tags = "2, 3, 4, 5, 6, 7")]
    pub operation: Option<NetworkCtrlOp>,
}

/// Operations of [`NetworkCtrl`].
#[derive(Clone, Oneof, PartialEq)]
pub enum NetworkCtrlOp {
    #[prost(message, tag = "2")]
    AddDevice(NetworkCtrlAddr),
    #[prost(message, tag = "3")]
    AddDeviceBulk(NetworkCtrlAddrs),
    #[prost(message, tag = "4")]
    AddDeviceRange(NetworkCtrlAddrRange),
    #[prost(message, tag = "5")]
    DelDevice(NetworkCtrlAddr),
    #[prost(message, tag = "6")]
    DelDeviceBulk(NetworkCtrlAddrs),
    #[prost(message, tag = "7")]
    DelDeviceRange(NetworkCtrlAddrRange),
}

#[derive(Clone, Message, PartialEq)]
pub struct NetworkCtrlAddr {
    #[prost(string, tag = "1")]
    pub network_addr: String,
}

#[derive(Clone, Message, PartialEq)]
pub struct NetworkCtrlAddrs {
    #[prost(string, repeated, tag = "1")]
    pub network_addrs: Vec<String>,
}

#[derive(Clone, Message, PartialEq)]
pub struct NetworkCtrlAddrRange {
    #[prost(string, tag = "1")]
    pub start_addr: String,
    #[prost(string, tag = "2")]
    pub end_addr: String,
}
