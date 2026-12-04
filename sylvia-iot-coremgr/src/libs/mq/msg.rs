//! Protobuf messages of coremgr queues. The definitions are in `proto/sylvia-iot-coremgr.proto`.

pub use prost::Message;
use prost::Oneof;

pub use sylvia_iot_corelib::msg::{
    Format, JSON, PROTOBUF, bytes_to_json, json_to_bytes, ms_to_time, time_to_ms,
};

/// coremgr.data
#[derive(Clone, Message, PartialEq)]
pub struct DataMsg {
    #[prost(oneof = "DataKind", tags = "1")]
    pub kind: Option<DataKind>,
}

/// Kinds of [`DataMsg`].
#[derive(Clone, Oneof, PartialEq)]
pub enum DataKind {
    #[prost(message, tag = "1")]
    Operation(DataOperation),
}

#[derive(Clone, Message, PartialEq)]
pub struct DataOperation {
    #[prost(string, tag = "1")]
    pub data_id: String,
    #[prost(int64, tag = "2")]
    pub req_time: i64,
    #[prost(int64, tag = "3")]
    pub res_time: i64,
    #[prost(int64, tag = "4")]
    pub latency_ms: i64,
    #[prost(int32, tag = "5")]
    pub status: i32,
    #[prost(string, tag = "6")]
    pub source_ip: String,
    #[prost(string, tag = "7")]
    pub method: String,
    #[prost(string, tag = "8")]
    pub path: String,
    #[prost(bytes = "vec", optional, tag = "9")]
    pub body: Option<Vec<u8>>,
    #[prost(string, tag = "10")]
    pub user_id: String,
    #[prost(string, tag = "11")]
    pub client_id: String,
    #[prost(string, optional, tag = "12")]
    pub err_code: Option<String>,
    #[prost(string, optional, tag = "13")]
    pub err_message: Option<String>,
}
