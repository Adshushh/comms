// basic limits so one person can't take the server down

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// high because a whole college can be behind one ip
pub const MAX_CONNS_PER_IP: usize = 150;
// the site only connects after GO so nobody real sits idle
pub const LOBBY_TIMEOUT: Duration = Duration::from_secs(30);
// messages per connection. joining a full room sends around 80 at once
const BURST: f64 = 200.0;
const PER_SECOND: f64 = 50.0;

#[derive(Default)]
pub struct ConnLimit {
    open: Mutex<HashMap<IpAddr, usize>>,
}

impl ConnLimit {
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

// frees the slot when dropped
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
                open.remove(&self.ip);
            }
        }
    }
}

// token bucket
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

        drop(slots);
        assert_eq!(limit.open_for(ip), 0);
        assert!(limit.try_open(ip).is_some());
    }

    #[test]
    fn message_budget_allows_bursts_but_not_floods() {
        let t0 = Instant::now();
        let mut budget = MessageBudget::new(t0);
        for _ in 0..BURST as usize {
            assert!(budget.take(t0));
        }
        assert!(!budget.take(t0));
        let t1 = t0 + Duration::from_secs(1);
        for _ in 0..PER_SECOND as usize {
            assert!(budget.take(t1));
        }
        assert!(!budget.take(t1));
    }
}
