//! Limits that stop one person overloading the server ("denial of service"):
//! too many open connections, connections that never join a room, and
//! flooding messages.
//!
//! These don't stop a big attack from thousands of machines (nothing on one
//! small server can), but one person with one script can't knock it over.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Open connections allowed from one IP at once. Generous, because a whole
/// college or office often shares one public IP.
pub const MAX_CONNS_PER_IP: usize = 150;
/// A connection that isn't in a room for this long is closed. The website
/// only connects when you press GO, so real users never sit idle.
pub const LOBBY_TIMEOUT: Duration = Duration::from_secs(30);
/// Message speed limit per connection: a burst of this many...
const BURST: f64 = 200.0;
/// ...refilling at this many per second. Joining a full room sends ~80
/// setup messages at once, well inside the burst.
const PER_SECOND: f64 = 50.0;

/// Counts open connections per IP.
#[derive(Default)]
pub struct ConnLimit {
    open: Mutex<HashMap<IpAddr, usize>>,
}

impl ConnLimit {
    /// Reserve a connection slot for `ip`, or `None` if it already has the
    /// maximum. The slot frees itself when dropped (when the connection ends).
    pub fn try_open(self: &Arc<Self>, ip: IpAddr) -> Option<ConnSlot> {
        let mut open = self.open.lock().unwrap();
        let count = open.entry(ip).or_insert(0);
        if *count >= MAX_CONNS_PER_IP {
            return None;
        }
        *count += 1;
        Some(ConnSlot {
            limit: self.clone(),
            ip,
        })
    }

    #[cfg(test)]
    fn open_for(&self, ip: IpAddr) -> usize {
        self.open.lock().unwrap().get(&ip).copied().unwrap_or(0)
    }
}

/// One reserved connection. `Drop` runs automatically when it goes out of
/// scope (like Python's `with` block ending), however the connection ended,
/// so the count can never leak.
pub struct ConnSlot {
    limit: Arc<ConnLimit>,
    ip: IpAddr,
}

impl Drop for ConnSlot {
    fn drop(&mut self) {
        let mut open = self.limit.open.lock().unwrap();
        if let Some(count) = open.get_mut(&self.ip) {
            *count -= 1;
            if *count == 0 {
                open.remove(&self.ip); // don't keep empty entries forever
            }
        }
    }
}

/// A "token bucket": the bucket holds up to BURST tokens and refills at
/// PER_SECOND. Each message costs one token; an empty bucket means the
/// client is flooding.
pub struct MessageBudget {
    tokens: f64,
    last: Instant,
}

impl MessageBudget {
    pub fn new(now: Instant) -> Self {
        MessageBudget {
            tokens: BURST,
            last: now,
        }
    }

    /// Spend one token. `false` if there are none left.
    pub fn take(&mut self, now: Instant) -> bool {
        let elapsed = now.duration_since(self.last).as_secs_f64();
        self.tokens = (self.tokens + elapsed * PER_SECOND).min(BURST);
        self.last = now;
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connections_per_ip_are_capped_and_freed() {
        let limit = Arc::new(ConnLimit::default());
        let ip: IpAddr = "203.0.113.7".parse().unwrap();
        let other: IpAddr = "203.0.113.8".parse().unwrap();

        let slots: Vec<_> = (0..MAX_CONNS_PER_IP)
            .map(|_| limit.try_open(ip).expect("under the cap"))
            .collect();
        assert!(limit.try_open(ip).is_none(), "one too many");
        assert!(limit.try_open(other).is_some(), "other IPs aren't affected");

        drop(slots); // all those connections close
        assert_eq!(limit.open_for(ip), 0);
        assert!(limit.try_open(ip).is_some());
    }

    #[test]
    fn message_budget_allows_bursts_but_not_floods() {
        let t0 = Instant::now();
        let mut budget = MessageBudget::new(t0);
        // A burst of setup messages (joining a full room) is fine.
        for _ in 0..BURST as usize {
            assert!(budget.take(t0));
        }
        // Keep going without pause: refused.
        assert!(!budget.take(t0));
        // A second later it has refilled a bit.
        let t1 = t0 + Duration::from_secs(1);
        for _ in 0..PER_SECOND as usize {
            assert!(budget.take(t1));
        }
        assert!(!budget.take(t1));
    }
}
