use std::error::Error as StdError;

use async_trait::async_trait;
use laboratory::{SpecContext, Suite, describe, expect};

use general_mq::{MsgProps, queue::Message};

use crate::TestState;

/// The message that uses the default implementations.
struct TestMessage;

#[async_trait]
impl Message for TestMessage {
    fn payload(&self) -> &[u8] {
        &[]
    }

    fn content_type(&self) -> Option<&str> {
        None
    }

    async fn ack(&self) -> Result<(), Box<dyn StdError + Send + Sync>> {
        Ok(())
    }

    async fn nack(&self) -> Result<(), Box<dyn StdError + Send + Sync>> {
        Ok(())
    }
}

pub fn suite() -> Suite<TestState> {
    describe("queue", |context| {
        context.it("MsgProps", msg_props);
        context.it("Message::headers() default", message_headers);
    })
}

/// Test [`MsgProps`] setters.
fn msg_props(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let props = MsgProps::new();
    expect(props.content_type).to_equal(None)?;
    expect(props.headers.len()).to_equal(0)?;

    let props = MsgProps::new()
        .content_type(Some("application/json"))
        .header("k1", "v1")
        .header("k2", "v2");
    expect(props.content_type.as_deref()).to_equal(Some("application/json"))?;
    expect(props.headers.clone()).to_equal(vec![
        ("k1".to_string(), "v1".to_string()),
        ("k2".to_string(), "v2".to_string()),
    ])?;

    let props = props
        .content_type(None)
        .headers(vec![("k".to_string(), "v".to_string())]);
    expect(props.content_type).to_equal(None)?;
    expect(props.headers).to_equal(vec![("k".to_string(), "v".to_string())])
}

/// Test the default [`Message::headers`].
fn message_headers(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    expect(TestMessage.headers().len()).to_equal(0)
}
