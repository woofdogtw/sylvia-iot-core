use jiff::Timestamp;
use laboratory::{SpecContext, expect};

use sylvia_iot_corelib::{strings, timestamp};

use crate::TestState;

/// Test [`timestamp::now_ms`].
pub fn now_ms(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let before = Timestamp::now().as_millisecond();
    let now = timestamp::now_ms();
    let after = Timestamp::now().as_millisecond();
    expect(now.subsec_nanosecond() % 1_000_000).to_equal(0)?;
    expect(now.as_millisecond() >= before && now.as_millisecond() <= after).to_equal(true)
}

/// Test [`timestamp::from_millis`].
pub fn from_millis(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    expect(strings::time_str(&timestamp::from_millis(1629469195228)))
        .to_equal("2021-08-20T14:19:55.228Z".to_string())?;
    expect(timestamp::from_millis(i64::MAX)).to_equal(Timestamp::MAX)?;
    expect(timestamp::from_millis(i64::MIN)).to_equal(Timestamp::MIN)
}
