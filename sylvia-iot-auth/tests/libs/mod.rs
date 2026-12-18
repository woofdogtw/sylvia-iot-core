use laboratory::{Suite, describe};

use crate::TestState;

mod config;
mod limiter;

pub fn suite() -> Suite<TestState> {
    describe("libs", |context| {
        context.describe("config", |context| {
            context.it("apply_default", config::apply_default);
            context.it("reg_args", config::reg_args);
            context.it("read_args", config::read_args);
        });
        context.describe("limiter", |context| {
            context.it("SignUpLimiter", limiter::sign_up);
        });
    })
}
