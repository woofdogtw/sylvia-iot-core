use laboratory::{SpecContext, Suite, describe, expect};

use general_mq::Error;

use crate::TestState;

pub fn suite() -> Suite<TestState> {
    describe("Error", |context| {
        context.it("fmt()", fmt);
    })
}

/// Test [`Error`] `Display`.
fn fmt(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    expect(Error::NoMsgHandler.to_string().as_str()).to_equal("no message handler")?;
    expect(Error::NotConnected.to_string().as_str()).to_equal("not connected")?;
    expect(Error::QueueIsReceiver.to_string().as_str()).to_equal("this queue is a receiver")?;
    expect(Error::PacketTooLarge.to_string().as_str()).to_equal("packet too large")
}
