//! STUN/TURN servers for the browsers (`iceServers` in `created` / `joined`).
//!
//! With `TURN_SECRET` and `TURN_HOST` set, everyone gets our own coturn: STUN
//! (to learn their public address) and TURN (a relay for when no direct path
//! works). TURN needs a login, but a password in the web page would be public,
//! so we use coturn's `use-auth-secret` scheme instead: coturn and this server
//! share a secret, and each login is made on the spot:
//!
//! - username = "<expiry unix time>:<random id>"
//! - password = base64(HMAC-SHA1(secret, username))
//!
//! coturn recomputes the password with the same secret and refuses expired
//! usernames, so a leaked login stops working by itself.
//!
//! Cloudflare's relay goes first when it's set up (see `cloudflare.rs`).
//!
//! Without any of those settings (your laptop, the tests) it falls back to Google's
//! public STUN server and there is no relay.

use crate::protocol::IceServer;
use base64::{Engine, engine::general_purpose::STANDARD};
use hmac::{Hmac, KeyInit, Mac};
use rand::Rng;
use sha1::Sha1;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How long a login works. Long enough for a long evening in one room: coturn
/// also checks it when a running relay is refreshed.
const LOGIN_LIFETIME: Duration = Duration::from_secs(24 * 60 * 60);

/// coturn's port for both STUN and TURN.
const PORT: u16 = 3478;

pub struct TurnConfig {
    secret: String,
    /// The name browsers use to reach coturn, e.g. "squackroom.duckdns.org".
    host: String,
}

impl TurnConfig {
    /// Reads `TURN_SECRET` and `TURN_HOST`; None unless both are set.
    pub fn from_env() -> Option<Self> {
        let secret = std::env::var("TURN_SECRET")
            .ok()
            .filter(|s| !s.is_empty())?;
        let host = std::env::var("TURN_HOST").ok().filter(|h| !h.is_empty())?;
        Some(Self { secret, host })
    }
}

/// Set once at startup by `init`; read by `ice_servers`.
static CONFIG: OnceLock<Option<TurnConfig>> = OnceLock::new();

/// Read the settings once, at startup. Returns whether TURN is on.
pub fn init() -> bool {
    CONFIG.get_or_init(TurnConfig::from_env).is_some()
}

/// The `iceServers` to hand a browser that just entered a room.
pub fn ice_servers() -> Vec<IceServer> {
    if let Some(servers) = crate::cloudflare::ice_servers() {
        return servers;
    }
    let user_id = format!("{:08x}", rand::rng().random::<u32>());
    ice_servers_with(
        CONFIG.get().and_then(Option::as_ref),
        SystemTime::now(),
        &user_id,
    )
}

/// The testable part: everything comes in as arguments.
fn ice_servers_with(config: Option<&TurnConfig>, now: SystemTime, user_id: &str) -> Vec<IceServer> {
    let Some(config) = config else {
        return vec![IceServer {
            urls: vec!["stun:stun.l.google.com:19302".into()],
            username: None,
            credential: None,
        }];
    };
    let expiry = now.duration_since(UNIX_EPOCH).unwrap_or_default() + LOGIN_LIFETIME;
    // A random id per login, so coturn's per-user limits apply to one person
    // rather than to everyone at once.
    let username = format!("{}:{user_id}", expiry.as_secs());
    let credential = password(&config.secret, &username);
    let host = &config.host;
    vec![
        IceServer {
            urls: vec![format!("stun:{host}:{PORT}")],
            username: None,
            credential: None,
        },
        IceServer {
            // UDP first (best for audio); TCP for networks that block UDP.
            urls: vec![
                format!("turn:{host}:{PORT}?transport=udp"),
                format!("turn:{host}:{PORT}?transport=tcp"),
            ],
            username: Some(username),
            credential: Some(credential),
        },
    ]
}

/// base64(HMAC-SHA1(secret, username)), the password coturn expects.
fn password(secret: &str, username: &str) -> String {
    let mut mac =
        Hmac::<Sha1>::new_from_slice(secret.as_bytes()).expect("HMAC takes any key length");
    mac.update(username.as_bytes());
    STANDARD.encode(mac.finalize().into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> TurnConfig {
        TurnConfig {
            secret: "north".into(),
            host: "turn.example.org".into(),
        }
    }

    #[test]
    fn password_matches_coturn() {
        // Worked out separately with Python's hmac module.
        assert_eq!(
            password("north", "1700000000:ab12cd34"),
            "eGPxNSAtUtqO/s3hGGhTa4CrcQM="
        );
    }

    #[test]
    fn without_config_uses_public_stun_only() {
        let servers = ice_servers_with(None, SystemTime::now(), "x");
        assert_eq!(servers.len(), 1);
        assert!(servers[0].urls[0].starts_with("stun:"));
        assert!(servers[0].username.is_none());
    }

    #[test]
    fn with_config_gives_stun_and_turn_on_our_host() {
        let servers = ice_servers_with(Some(&config()), SystemTime::now(), "ab12cd34");
        assert_eq!(servers[0].urls, ["stun:turn.example.org:3478"]);
        assert_eq!(
            servers[1].urls,
            [
                "turn:turn.example.org:3478?transport=udp",
                "turn:turn.example.org:3478?transport=tcp"
            ]
        );
    }

    #[test]
    fn login_expires_a_day_later_and_is_signed() {
        let now = UNIX_EPOCH + Duration::from_secs(1_700_000_000 - 24 * 60 * 60);
        let turn = &ice_servers_with(Some(&config()), now, "ab12cd34")[1];
        assert_eq!(turn.username.as_deref(), Some("1700000000:ab12cd34"));
        assert_eq!(
            turn.credential.as_deref(),
            Some("eGPxNSAtUtqO/s3hGGhTa4CrcQM=")
        );
    }
}
