use laboratory::{SpecContext, expect};
use serde_json::{Map, Value};

use sylvia_iot_corelib::msg::{self, Format};

use crate::TestState;

/// Test [`Format`] conversions.
pub fn format(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    expect(Format::default()).to_equal(Format::Json)?;
    for (format, name, value, content_type) in [
        (Format::Json, "json", 0, None),
        (Format::Protobuf, "protobuf", 1, Some(msg::PROTOBUF)),
    ] {
        expect(format.as_str()).to_equal(name)?;
        expect(Format::from_name(name)).to_equal(Some(format))?;
        expect(format.as_i32()).to_equal(value)?;
        expect(Format::from_i32(value)).to_equal(format)?;
        expect(format.content_type()).to_equal(content_type)?;
    }
    expect(Format::from_name("xml")).to_equal(None)?;
    expect(Format::from_i32(2)).to_equal(Format::Json)?;

    expect(Format::from_content_type(None)).to_equal(Some(Format::Json))?;
    expect(Format::from_content_type(Some(msg::JSON))).to_equal(Some(Format::Json))?;
    expect(Format::from_content_type(Some(msg::PROTOBUF))).to_equal(Some(Format::Protobuf))?;
    expect(Format::from_content_type(Some("application/protobuf")))
        .to_equal(Some(Format::Protobuf))?;
    expect(Format::from_content_type(Some("text/plain"))).to_equal(None)
}

/// Test serializing and deserializing [`Format`].
pub fn format_serde(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let value = match serde_json::to_string(&Format::Protobuf) {
        Err(e) => return Err(format!("serialize error: {}", e)),
        Ok(value) => value,
    };
    expect(value.as_str()).to_equal("\"protobuf\"")?;
    match serde_json::from_str::<Format>("\"json\"") {
        Err(e) => return Err(format!("deserialize error: {}", e)),
        Ok(format) => expect(format).to_equal(Format::Json)?,
    }
    expect(serde_json::from_str::<Format>("\"xml\"").is_err()).to_equal(true)?;
    expect(serde_json::from_str::<Format>("1").is_err()).to_equal(true)
}

/// Test time conversions.
pub fn time(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    expect(msg::time_to_ms("2021-08-20T14:19:55.228Z")).to_equal(1629469195228)?;
    expect(msg::time_to_ms("invalid")).to_equal(0)?;
    expect(msg::ms_to_time(1629469195228)).to_equal("2021-08-20T14:19:55.228Z".to_string())
}

/// Test JSON conversions.
pub fn json(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut object = Map::new();
    object.insert("key".to_string(), Value::String("value".to_string()));
    let bytes = msg::json_to_bytes(&object);
    expect(bytes.as_slice()).to_equal(b"{\"key\":\"value\"}".as_slice())?;
    expect(msg::bytes_to_json(bytes.as_slice())).to_equal(Ok(object))?;
    expect(msg::bytes_to_json(b"[1]").is_err()).to_equal(true)?;
    expect(msg::bytes_to_json(b"{").is_err()).to_equal(true)
}
