use std::net::{IpAddr, Ipv4Addr};

use laboratory::{SpecContext, expect};

use sylvia_iot_auth::libs::limiter::SignUpLimiter;

use crate::TestState;

/// Test [`SignUpLimiter`].
pub fn sign_up(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    // Limits of one IP address and all IP addresses.
    let limiter = SignUpLimiter::new(2, 3);
    let ip1 = Some(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1)));
    let ip2 = Some(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 2)));
    expect(limiter.try_attempt(ip1)).to_equal(true)?;
    expect(limiter.try_attempt(ip1)).to_equal(true)?;
    expect(limiter.try_attempt(ip1)).to_equal(false)?;
    expect(limiter.try_attempt(ip2)).to_equal(true)?;
    expect(limiter.try_attempt(ip2)).to_equal(false)?;
    expect(limiter.try_attempt(None)).to_equal(false)?;

    // No limits.
    let limiter = SignUpLimiter::new(0, 0);
    for _ in 0..10 {
        expect(limiter.try_attempt(ip1)).to_equal(true)?;
        expect(limiter.try_attempt(None)).to_equal(true)?;
    }

    // New IP addresses are rejected when the limiter keeps too many IP addresses.
    let limiter = SignUpLimiter::new(1, 0);
    for i in 0..10000u32 {
        let ip = Some(IpAddr::V4(Ipv4Addr::from(0x0a000000 + i)));
        if !limiter.try_attempt(ip) {
            return Err(format!("IP address {} rejected", i));
        }
    }
    let ip = Some(IpAddr::V4(Ipv4Addr::from(0x0a000000 + 10000)));
    expect(limiter.try_attempt(ip)).to_equal(false)?;
    let ip = Some(IpAddr::V4(Ipv4Addr::from(0x0a000000)));
    expect(limiter.try_attempt(ip)).to_equal(false)?;
    expect(limiter.try_attempt(None)).to_equal(true)
}
