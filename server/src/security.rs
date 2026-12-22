// pin lockout and rate limits. 4 digits is only 10000 options.
// now is passed in so the tests can fake time

use crate::protocol::ErrorCode;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const MAX_WRONG_PINS: u32 = 5;
const LOCKOUT: Duration = Duration::from_secs(5 * 60);
// high because colleges share one ip
const MAX_ATTEMPTS: u32 = 120;
// this is the one that stops guessing
const MAX_FAILURES: u32 = 20;
const WINDOW: Duration = Duration::from_secs(60);

struct WrongPins {
    count: u32,
    locked_until: Option<Instant>,
    last: Instant,
}

struct Attempts {
    window_start: Instant,
    count: u32,
    failures: u32,
}

#[derive(Default)]
struct Inner {
    // per room, so other rooms still work
    wrong_pins: HashMap<(IpAddr, String), WrongPins>,
    attempts: HashMap<IpAddr, Attempts>,
}

impl Inner {
    fn attempts_of(&mut self, ip: IpAddr, now: Instant) -> &mut Attempts {
        let fresh = Attempts {
            window_start: now,
            count: 0,
            failures: 0,
        };
        let a = self.attempts.entry(ip).or_insert(fresh);
        if now.duration_since(a.window_start) >= WINDOW {
            a.window_start = now;
            a.count = 0;
            a.failures = 0;
        }
        a
    }
}

#[derive(Default)]
pub struct Guard {
    inner: Mutex<Inner>,
}

impl Guard {
    pub fn allow_attempt(&self, ip: IpAddr, now: Instant) -> Result<(), ErrorCode> {
        let mut inner = self.inner.lock().unwrap();
        let a = inner.attempts_of(ip, now);
        a.count = a.count.saturating_add(1);
        if a.count > MAX_ATTEMPTS || a.failures >= MAX_FAILURES {
            Err(ErrorCode::RateLimited)
        } else {
            Ok(())
        }
    }

    pub fn record_failure(&self, ip: IpAddr, now: Instant) {
        let mut inner = self.inner.lock().unwrap();
        let a = inner.attempts_of(ip, now);
        a.failures = a.failures.saturating_add(1);
    }

    pub fn check_locked(&self, ip: IpAddr, code: &str, now: Instant) -> Result<(), ErrorCode> {
        let inner = self.inner.lock().unwrap();
        match inner.wrong_pins.get(&(ip, code.to_string())) {
            Some(w) if w.locked_until.is_some_and(|until| now < until) => Err(ErrorCode::Locked),
            _ => Ok(()),
        }
    }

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
            // old lockout is over
            w.count = 0;
            w.locked_until = None;
        }
        w.count += 1;
        w.last = now;
        if w.count >= MAX_WRONG_PINS {
            w.locked_until = Some(now + LOCKOUT);
        }
    }

    // runs every minute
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
        // other rooms still work
        assert_eq!(guard.check_locked(IP, "ABCDE", t), Ok(()));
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
        assert_eq!(guard.allow_attempt(IP, t + WINDOW), Ok(()));
    }

    #[test]
    fn failures_have_a_lower_limit() {
        let guard = Guard::default();
        let t = Instant::now();
        for _ in 0..MAX_FAILURES {
            assert_eq!(guard.allow_attempt(IP, t), Ok(()));
            guard.record_failure(IP, t);
        }
        assert_eq!(guard.allow_attempt(IP, t), Err(ErrorCode::RateLimited));
        assert_eq!(guard.allow_attempt(IP, t + WINDOW), Ok(()));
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
