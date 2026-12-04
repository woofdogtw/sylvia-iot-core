//! Protobuf messages of broker queues. The definitions are in `proto/sylvia-iot-broker.proto`.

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

/// broker.data
#[derive(Clone, Message, PartialEq)]
pub struct DataMsg {
    #[prost(oneof = "DataKind", tags = "1, 2, 3, 4, 5, 6")]
    pub kind: Option<DataKind>,
}

/// Kinds of [`DataMsg`].
#[derive(Clone, Oneof, PartialEq)]
pub enum DataKind {
    #[prost(message, tag = "1")]
    ApplicationUlData(DataApplicationUlData),
    #[prost(message, tag = "2")]
    ApplicationDlData(DataApplicationDlData),
    #[prost(message, tag = "3")]
    ApplicationDlDataResult(DataDlDataResult),
    #[prost(message, tag = "4")]
    NetworkUlData(DataNetworkUlData),
    #[prost(message, tag = "5")]
    NetworkDlData(DataNetworkDlData),
    #[prost(message, tag = "6")]
    NetworkDlDataResult(DataDlDataResult),
}

#[derive(Clone, Message, PartialEq)]
pub struct DataApplicationUlData {
    #[prost(string, tag = "1")]
    pub data_id: String,
    #[prost(int64, tag = "2")]
    pub proc: i64,
    #[prost(int64, tag = "3")]
    pub publish: i64,
    #[prost(string, optional, tag = "4")]
    pub unit_code: Option<String>,
    #[prost(string, tag = "5")]
    pub network_code: String,
    #[prost(string, tag = "6")]
    pub network_addr: String,
    #[prost(string, tag = "7")]
    pub unit_id: String,
    #[prost(string, tag = "8")]
    pub device_id: String,
    #[prost(int64, tag = "9")]
    pub time: i64,
    #[prost(string, tag = "10")]
    pub profile: String,
    #[prost(bytes = "vec", tag = "11")]
    pub data: Vec<u8>,
    #[prost(bytes = "vec", optional, tag = "12")]
    pub extension: Option<Vec<u8>>,
}

#[derive(Clone, Message, PartialEq)]
pub struct DataApplicationDlData {
    #[prost(string, tag = "1")]
    pub data_id: String,
    #[prost(int64, tag = "2")]
    pub proc: i64,
    #[prost(sint32, tag = "3")]
    pub status: i32,
    #[prost(string, tag = "4")]
    pub unit_id: String,
    #[prost(string, optional, tag = "5")]
    pub device_id: Option<String>,
    #[prost(string, optional, tag = "6")]
    pub network_code: Option<String>,
    #[prost(string, optional, tag = "7")]
    pub network_addr: Option<String>,
    #[prost(string, tag = "8")]
    pub profile: String,
    #[prost(bytes = "vec", tag = "9")]
    pub data: Vec<u8>,
    #[prost(bytes = "vec", optional, tag = "10")]
    pub extension: Option<Vec<u8>>,
}

#[derive(Clone, Message, PartialEq)]
pub struct DataNetworkUlData {
    #[prost(string, tag = "1")]
    pub data_id: String,
    #[prost(int64, tag = "2")]
    pub proc: i64,
    #[prost(string, optional, tag = "3")]
    pub unit_code: Option<String>,
    #[prost(string, tag = "4")]
    pub network_code: String,
    #[prost(string, tag = "5")]
    pub network_addr: String,
    #[prost(string, optional, tag = "6")]
    pub unit_id: Option<String>,
    #[prost(string, optional, tag = "7")]
    pub device_id: Option<String>,
    #[prost(int64, tag = "8")]
    pub time: i64,
    #[prost(string, tag = "9")]
    pub profile: String,
    #[prost(bytes = "vec", tag = "10")]
    pub data: Vec<u8>,
    #[prost(bytes = "vec", optional, tag = "11")]
    pub extension: Option<Vec<u8>>,
}

#[derive(Clone, Message, PartialEq)]
pub struct DataNetworkDlData {
    #[prost(string, tag = "1")]
    pub data_id: String,
    #[prost(int64, tag = "2")]
    pub proc: i64,
    #[prost(int64, tag = "3")]
    pub publish: i64,
    #[prost(sint32, tag = "4")]
    pub status: i32,
    #[prost(string, tag = "5")]
    pub unit_id: String,
    #[prost(string, tag = "6")]
    pub device_id: String,
    #[prost(string, tag = "7")]
    pub network_code: String,
    #[prost(string, tag = "8")]
    pub network_addr: String,
    #[prost(string, tag = "9")]
    pub profile: String,
    #[prost(bytes = "vec", tag = "10")]
    pub data: Vec<u8>,
    #[prost(bytes = "vec", optional, tag = "11")]
    pub extension: Option<Vec<u8>>,
}

#[derive(Clone, Message, PartialEq)]
pub struct DataDlDataResult {
    #[prost(string, tag = "1")]
    pub data_id: String,
    #[prost(int64, tag = "2")]
    pub resp: i64,
    #[prost(sint32, tag = "3")]
    pub status: i32,
}

/// broker.ctrl.[function]
#[derive(Clone, Message, PartialEq)]
pub struct BrokerCtrl {
    #[prost(oneof = "BrokerCtrlOp", tags = "1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11")]
    pub operation: Option<BrokerCtrlOp>,
}

/// Operations of [`BrokerCtrl`].
#[derive(Clone, Oneof, PartialEq)]
pub enum BrokerCtrlOp {
    #[prost(message, tag = "1")]
    DelUnit(CtrlDelUnit),
    #[prost(message, tag = "2")]
    DelApplication(CtrlDelApplication),
    #[prost(message, tag = "3")]
    AddManager(CtrlAddManager),
    #[prost(string, tag = "4")]
    DelManager(String),
    #[prost(message, tag = "5")]
    DelNetwork(CtrlDelNetwork),
    #[prost(message, tag = "6")]
    DelDevice(CtrlDelDevice),
    #[prost(message, tag = "7")]
    DelDeviceBulk(CtrlDelDeviceBulk),
    #[prost(message, tag = "8")]
    DelDeviceRoute(CtrlDelDeviceRoute),
    #[prost(message, tag = "9")]
    DelDeviceRouteBulk(CtrlDelDeviceRouteBulk),
    #[prost(message, tag = "10")]
    DelNetworkRoute(CtrlDelNetworkRoute),
    #[prost(message, tag = "11")]
    SetFormat(CtrlSetFormat),
}

#[derive(Clone, Message, PartialEq)]
pub struct CtrlDelUnit {
    #[prost(string, tag = "1")]
    pub unit_id: String,
    #[prost(string, tag = "2")]
    pub unit_code: String,
}

#[derive(Clone, Message, PartialEq)]
pub struct CtrlDelApplication {
    #[prost(string, tag = "1")]
    pub unit_id: String,
    #[prost(string, tag = "2")]
    pub unit_code: String,
    #[prost(string, tag = "3")]
    pub application_id: String,
    #[prost(string, tag = "4")]
    pub application_code: String,
}

#[derive(Clone, Message, PartialEq)]
pub struct CtrlAddManager {
    #[prost(string, tag = "1")]
    pub host_uri: String,
    #[prost(message, optional, tag = "2")]
    pub mgr_options: Option<CtrlMgrOptions>,
}

#[derive(Clone, Message, PartialEq)]
pub struct CtrlMgrOptions {
    #[prost(string, tag = "1")]
    pub unit_id: String,
    #[prost(string, tag = "2")]
    pub unit_code: String,
    #[prost(string, tag = "3")]
    pub id: String,
    #[prost(string, tag = "4")]
    pub name: String,
    #[prost(uint32, optional, tag = "5")]
    pub prefetch: Option<u32>,
    #[prost(bool, tag = "6")]
    pub persistent: bool,
    #[prost(string, optional, tag = "7")]
    pub shared_prefix: Option<String>,
    /// `0` for JSON and `1` for Protobuf. See [`Format::as_i32()`].
    #[prost(int32, tag = "8")]
    pub format: i32,
}

#[derive(Clone, Message, PartialEq)]
pub struct CtrlDelNetwork {
    #[prost(string, optional, tag = "1")]
    pub unit_id: Option<String>,
    #[prost(string, optional, tag = "2")]
    pub unit_code: Option<String>,
    #[prost(string, tag = "3")]
    pub network_id: String,
    #[prost(string, tag = "4")]
    pub network_code: String,
}

#[derive(Clone, Message, PartialEq)]
pub struct CtrlDelDevice {
    #[prost(string, tag = "1")]
    pub unit_id: String,
    #[prost(string, optional, tag = "2")]
    pub unit_code: Option<String>,
    #[prost(string, tag = "3")]
    pub network_id: String,
    #[prost(string, tag = "4")]
    pub network_code: String,
    #[prost(string, tag = "5")]
    pub network_addr: String,
    #[prost(string, tag = "6")]
    pub device_id: String,
}

#[derive(Clone, Message, PartialEq)]
pub struct CtrlDelDeviceBulk {
    #[prost(string, tag = "1")]
    pub unit_id: String,
    #[prost(string, optional, tag = "2")]
    pub unit_code: Option<String>,
    #[prost(string, tag = "3")]
    pub network_id: String,
    #[prost(string, tag = "4")]
    pub network_code: String,
    #[prost(string, repeated, tag = "5")]
    pub network_addrs: Vec<String>,
    #[prost(string, repeated, tag = "6")]
    pub device_ids: Vec<String>,
}

#[derive(Clone, Message, PartialEq)]
pub struct CtrlDelDeviceRoute {
    #[prost(string, tag = "1")]
    pub device_id: String,
}

#[derive(Clone, Message, PartialEq)]
pub struct CtrlDelDeviceRouteBulk {
    #[prost(string, repeated, tag = "1")]
    pub device_ids: Vec<String>,
}

#[derive(Clone, Message, PartialEq)]
pub struct CtrlDelNetworkRoute {
    #[prost(string, tag = "1")]
    pub unit_id: String,
    #[prost(string, optional, tag = "2")]
    pub unit_code: Option<String>,
    #[prost(string, tag = "3")]
    pub network_id: String,
    #[prost(string, tag = "4")]
    pub network_code: String,
}

#[derive(Clone, Message, PartialEq)]
pub struct CtrlSetFormat {
    #[prost(string, tag = "1")]
    pub key: String,
    #[prost(int32, tag = "2")]
    pub format: i32,
}
