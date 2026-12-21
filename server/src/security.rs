//! Abuse protection: wrong-PIN lockout and a per-IP rate limit.
//!
//! A 4-digit PIN only has 10,000 options, so without limits a script could
//! try them all in seconds. With 5 tries per 5 minutes it would take days,
//! and the rate limit stops anyone sweeping through room codes.
//!
//! Every function takes `now` as an argument instead of reading the clock
//! itself, so tests can pretend time has passed.

use crate::protocol::ErrorCode;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const MAX_WRONG_PINS: u32 = 5;
const LOCKOUT: Duration = Duration::from_secs(5 * 60);
/// Create + join attempts allowed per IP in each window.
const MAX_ATTEMPTS: u32 = 20;
const WINDOW: Duration = Duration::from_secs(60);

struct WrongPins {
    count: u32,
    locked_until: Option<Instant>,
    last: Instant,
}

struct Attempts {
    window_start: Instant,
    count: u32,
}

#[derive(Default)]
struct Inner {
    /// Keyed by (IP, room code): a lockout only blocks that one room.
    wrong_pins: HashMap<(IpAddr, String), WrongPins>,
    attempts: HashMap<IpAddr, Attempts>,
}

#[derive(Default)]
pub struct Guard {
    inner: Mutex<Inner>,
}

impl Guard {
    /// Count one create or join attempt from `ip`.
    /// Fails with `RATE_LIMITED` if they've made too many this minute.
    pub fn allow_attempt(&self, ip: IpAddr, now: Instant) -> Result<(), ErrorCode> {
        let mut inner = self.inner.lock().unwrap();
        let a = inner.attempts.entry(ip).or_insert(Attempts {
            window_start: now,
            count: 0,
        });
        if now.duration_since(a.window_start) >= WINDOW {
            *a = Attempts {
                window_start: now,
                count: 0,
            }; // new minute
        }
        a.count = a.count.saturating_add(1);
        if a.count > MAX_ATTEMPTS {
            Err(ErrorCode::RateLimited)
        } else {
            Ok(())
        }
    }

    /// Fails with `LOCKED` if `ip` is locked out of room `code`.
    pub fn check_locked(&self, ip: IpAddr, code: &str, now: Instant) -> Result<(), ErrorCode> {
        let inner = self.inner.lock().unwrap();
        match inner.wrong_pins.get(&(ip, code.to_string())) {
            Some(w) if w.locked_until.is_some_and(|until| now < until) => Err(ErrorCode::Locked),
            _ => Ok(()),
        }
    }

    /// Note a wrong PIN. The 5th one starts a lockout.
    pub fn record_wrong_pin(&self, ip: IpAddr, code: &str, now: Instant) {
        let mut inner = self.inner.lock().unwrap();
        let w = inner
            .wrong_pins
            .entry((ip, code.to_string()))
            .or_insert(WrongPins {
                count: 0,
                locked_until: None,
                last: now,
            });
        if w.locked_until.is_some_and(|until| now >= until) {
            // An old lockout ran out: start counting from zero again.
            w.count = 0;
            w.locked_until = None;
        }
        w.count += 1;
        w.last = now;
        if w.count >= MAX_WRONG_PINS {
            w.locked_until = Some(now + LOCKOUT);
        }
    }

    /// Forget entries that no longer matter, so memory doesn't grow forever.
    /// Called once a minute from a background task.
    pub fn prune(&self, now: Instant) {
        let mut inner = self.inner.lock().unwrap();
        inner
            .attempts
            .retain(|_, a| now.duration_since(a.window_start) < WINDOW);
        inner.wrong_pins.retain(|_, w| match w.locked_until {
            Some(until) => now < until,
            None => now.duration_since(w.last) < LOCKOUT,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IP: IpAddr = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);

    #[test]
    fn five_wrong_pins_lock_the_room() {
        let guard = Guard::default();
        let t = Instant::now();
        for _ in 0..4 {
            guard.record_wrong_pin(IP, "KXMRP", t);
        }
        assert_eq!(guard.check_locked(IP, "KXMRP", t), Ok(()));

        guard.record_wrong_pin(IP, "KXMRP", t);
        assert_eq!(guard.check_locked(IP, "KXMRP", t), Err(ErrorCode::Locked));
        // Other rooms are unaffected.
        assert_eq!(guard.check_locked(IP, "ABCDE", t), Ok(()));
        // Unlocked again after 5 minutes.
        assert_eq!(guard.check_locked(IP, "KXMRP", t + LOCKOUT), Ok(()));
    }

    #[test]
    fn attempts_are_rate_limited_per_minute() {
        let guard = Guard::default();
        let t = Instant::now();
        for _ in 0..MAX_ATTEMPTS {
            assert_eq!(guard.allow_attempt(IP, t), Ok(()));
        }
        assert_eq!(guard.allow_attempt(IP, t), Err(ErrorCode::RateLimited));
        assert_eq!(guard.allow_attempt(IP, t + WINDOW), Ok(())); // next minute
    }

    #[test]
    fn prune_forgets_expired_entries() {
        let guard = Guard::default();
        let t = Instant::now();
        guard.allow_attempt(IP, t).unwrap();
        guard.record_wrong_pin(IP, "KXMRP", t);
        guard.prune(t + LOCKOUT);
        let inner = guard.inner.lock().unwrap();
        assert!(inner.attempts.is_empty() && inner.wrong_pins.is_empty());
    }
}
