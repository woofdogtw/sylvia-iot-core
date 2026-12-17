//! Login attempt limits by account and by source IP address, and sign-up limits.

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

use axum::http::HeaderMap;

/// The login attempt limiter. The counters are kept in memory of each instance.
pub struct LoginLimiter {
    trusted_proxies: Vec<IpNet>,
    /// Consecutive failures to lock an account. 0 disables the limit.
    account_max_failures: u32,
    /// Maximum attempts of one IP address in one window. 0 disables the limit.
    ip_max_attempts: u32,
    inner: Mutex<Inner>,
}

/// The sign-up limiter. The counters are kept in memory of each instance.
pub struct SignUpLimiter {
    /// Maximum sign-ups of one IP address in one window. 0 disables the limit.
    ip_max_attempts: u32,
    /// Maximum sign-ups of all IP addresses in one window. 0 disables the limit.
    max_attempts: u32,
    inner: Mutex<SignUpInner>,
}

/// An IP network in CIDR notation.
struct IpNet {
    addr: IpAddr,
    prefix: u8,
}

struct Inner {
    accounts: HashMap<String, AccountEntry>,
    ips: HashMap<IpAddr, IpEntry>,
    swept_at: Instant,
}

struct SignUpInner {
    ips: HashMap<IpAddr, IpEntry>,
    all: IpEntry,
    swept_at: Instant,
}

struct AccountEntry {
    /// Consecutive failures.
    failures: u32,
    locked_until: Option<Instant>,
    /// The time to forget this entry.
    expires_at: Instant,
}

struct IpEntry {
    window_start: Instant,
    count: u32,
}

/// The first lock duration. It doubles for each further failure.
const ACCOUNT_LOCK_BASE: Duration = Duration::from_secs(60);
const ACCOUNT_LOCK_MAX: Duration = Duration::from_secs(3600);
/// The time to forget failures of an unlocked account.
const ACCOUNT_IDLE: Duration = Duration::from_secs(900);
const IP_WINDOW: Duration = Duration::from_secs(60);
const SWEEP_INTERVAL: Duration = Duration::from_secs(60);
/// Maximum IP addresses kept by the sign-up limiter. New IP addresses are rejected when full.
const SIGN_UP_MAX_IPS: usize = 10000;

impl LoginLimiter {
    /// Creates a limiter with trusted proxies (IP addresses or CIDR networks) and limits. 0 disables
    /// the limit.
    pub fn new(
        trusted_proxies: &[String],
        account_max_failures: u32,
        ip_max_attempts: u32,
    ) -> Result<Self, String> {
        let mut proxies = vec![];
        for proxy in trusted_proxies.iter() {
            proxies.push(IpNet::parse(proxy.as_str())?);
        }
        Ok(LoginLimiter {
            trusted_proxies: proxies,
            account_max_failures,
            ip_max_attempts,
            inner: Mutex::new(Inner {
                accounts: HashMap::new(),
                ips: HashMap::new(),
                swept_at: Instant::now(),
            }),
        })
    }

    /// Returns the client IP address. `X-Forwarded-For` is used only when the peer is a trusted
    /// proxy.
    pub fn client_ip(&self, peer: Option<IpAddr>, headers: &HeaderMap) -> Option<IpAddr> {
        let mut ip = peer?.to_canonical();
        if !self.is_trusted(&ip) {
            return Some(ip);
        }
        let values: Vec<&str> = headers
            .get_all("x-forwarded-for")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(','))
            .collect();
        for value in values.iter().rev() {
            match value.trim().parse::<IpAddr>() {
                Err(_) => break,
                Ok(addr) => {
                    ip = addr.to_canonical();
                    if !self.is_trusted(&ip) {
                        break;
                    }
                }
            }
        }
        Some(ip)
    }

    /// Counts one attempt. Returns `false` if the account is locked or the IP address exceeds the
    /// limit.
    pub fn try_attempt(&self, account: &str, ip: Option<IpAddr>) -> bool {
        let now = Instant::now();
        let mut inner = self.lock();
        inner.sweep(now);
        if let (Some(ip), true) = (ip, self.ip_max_attempts > 0) {
            let entry = inner.ips.entry(ip).or_insert(IpEntry {
                window_start: now,
                count: 0,
            });
            if !entry.try_count(now, self.ip_max_attempts) {
                return false;
            }
        }
        match inner.accounts.get(account.to_lowercase().as_str()) {
            Some(AccountEntry {
                locked_until: Some(until),
                ..
            }) => now >= *until,
            _ => true,
        }
    }

    /// Records a failed attempt of the account.
    pub fn fail(&self, account: &str) {
        let max_failures = self.account_max_failures;
        if max_failures == 0 {
            return;
        }
        let now = Instant::now();
        let mut inner = self.lock();
        let entry = inner
            .accounts
            .entry(account.to_lowercase())
            .or_insert(AccountEntry {
                failures: 0,
                locked_until: None,
                expires_at: now,
            });
        entry.failures = entry.failures.saturating_add(1);
        entry.expires_at = now + ACCOUNT_IDLE;
        if entry.failures >= max_failures {
            let shift = (entry.failures - max_failures).min(16);
            let lock = ACCOUNT_LOCK_BASE
                .saturating_mul(1 << shift)
                .min(ACCOUNT_LOCK_MAX);
            let until = now + lock;
            entry.locked_until = Some(until);
            entry.expires_at = until + ACCOUNT_LOCK_MAX;
        }
    }

    /// Clears failures of the account.
    pub fn succeed(&self, account: &str) {
        self.lock().accounts.remove(account.to_lowercase().as_str());
    }

    fn is_trusted(&self, ip: &IpAddr) -> bool {
        self.trusted_proxies.iter().any(|net| net.contains(ip))
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl SignUpLimiter {
    /// Creates a limiter with limits per IP address and for all IP addresses. 0 disables the limit.
    pub fn new(ip_max_attempts: u32, max_attempts: u32) -> Self {
        let now = Instant::now();
        SignUpLimiter {
            ip_max_attempts,
            max_attempts,
            inner: Mutex::new(SignUpInner {
                ips: HashMap::new(),
                all: IpEntry {
                    window_start: now,
                    count: 0,
                },
                swept_at: now,
            }),
        }
    }

    /// Counts one sign-up. Returns `false` if the IP address or all IP addresses exceed the limit.
    pub fn try_attempt(&self, ip: Option<IpAddr>) -> bool {
        let now = Instant::now();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.sweep(now);
        // Check the IP address first so that rejected attempts do not use the limit of all.
        if let (Some(ip), true) = (ip, self.ip_max_attempts > 0) {
            if !inner.ips.contains_key(&ip) && inner.ips.len() >= SIGN_UP_MAX_IPS {
                return false;
            }
            let entry = inner.ips.entry(ip).or_insert(IpEntry {
                window_start: now,
                count: 0,
            });
            if !entry.try_count(now, self.ip_max_attempts) {
                return false;
            }
        }
        self.max_attempts == 0 || inner.all.try_count(now, self.max_attempts)
    }
}

impl IpNet {
    fn parse(value: &str) -> Result<Self, String> {
        let (addr, prefix) = match value.split_once('/') {
            None => (value, None),
            Some((addr, prefix)) => (addr, Some(prefix)),
        };
        let addr = match addr.trim().parse::<IpAddr>() {
            Err(_) => return Err(format!("invalid trusted proxy: {}", value)),
            Ok(addr) => addr.to_canonical(),
        };
        let max = match addr {
            IpAddr::V4(_) => 32,
            IpAddr::V6(_) => 128,
        };
        let prefix = match prefix {
            None => max,
            Some(prefix) => match prefix.trim().parse::<u8>() {
                Ok(prefix) if prefix <= max => prefix,
                _ => return Err(format!("invalid trusted proxy: {}", value)),
            },
        };
        Ok(IpNet { addr, prefix })
    }

    fn contains(&self, ip: &IpAddr) -> bool {
        match (self.addr, ip) {
            (IpAddr::V4(net), IpAddr::V4(ip)) => {
                let mask = u32::MAX.checked_shl(32 - self.prefix as u32).unwrap_or(0);
                u32::from(net) & mask == u32::from(*ip) & mask
            }
            (IpAddr::V6(net), IpAddr::V6(ip)) => {
                let mask = u128::MAX.checked_shl(128 - self.prefix as u32).unwrap_or(0);
                u128::from(net) & mask == u128::from(*ip) & mask
            }
            _ => false,
        }
    }
}

impl IpEntry {
    /// Counts one attempt in the current window. Returns `false` if it exceeds `max`.
    fn try_count(&mut self, now: Instant, max: u32) -> bool {
        if now.duration_since(self.window_start) >= IP_WINDOW {
            self.window_start = now;
            self.count = 0;
        }
        if self.count >= max {
            return false;
        }
        self.count += 1;
        true
    }
}

impl Inner {
    fn sweep(&mut self, now: Instant) {
        if now.duration_since(self.swept_at) < SWEEP_INTERVAL {
            return;
        }
        self.swept_at = now;
        self.accounts.retain(|_, entry| entry.expires_at > now);
        self.ips
            .retain(|_, entry| now.duration_since(entry.window_start) < IP_WINDOW);
    }
}

impl SignUpInner {
    fn sweep(&mut self, now: Instant) {
        if now.duration_since(self.swept_at) < SWEEP_INTERVAL {
            return;
        }
        self.swept_at = now;
        self.ips
            .retain(|_, entry| now.duration_since(entry.window_start) < IP_WINDOW);
    }
}
