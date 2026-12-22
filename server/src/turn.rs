// stun/turn servers we give to the browser.
// logins are made with coturn's use-auth-secret:
//   username = expiry:random id
//   password = base64(hmac-sha1(secret, username))
// no TURN_SECRET/TURN_HOST = google stun and no relay

use crate::protocol::IceServer;
use base64::{Engine, engine::general_purpose::STANDARD};
use hmac::{Hmac, KeyInit, Mac};
use rand::Rng;
use sha1::Sha1;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

// coturn checks this again when a call refreshes
const LOGIN_LIFETIME: Duration = Duration::from_secs(24 * 60 * 60);

const PORT: u16 = 3478;

pub struct TurnConfig {
    secret: String,
    host: String,
}

impl TurnConfig {
    pub fn from_env() -> Option<Self> {
        let secret = std::env::var("TURN_SECRET")
            .ok()
            .filter(|s| !s.is_empty())?;
        let host = std::env::var("TURN_HOST").ok().filter(|h| !h.is_empty())?;
        Some(Self { secret, host })
    }
}

static CONFIG: OnceLock<Option<TurnConfig>> = OnceLock::new();

pub fn init() -> bool {
    CONFIG.get_or_init(TurnConfig::from_env).is_some()
}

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

fn ice_servers_with(config: Option<&TurnConfig>, now: SystemTime, user_id: &str) -> Vec<IceServer> {
    let Some(config) = config else {
        return vec![IceServer {
            urls: vec!["stun:stun.l.google.com:19302".into()],
            username: None,
            credential: None,
        }];
    };
    let expiry = now.duration_since(UNIX_EPOCH).unwrap_or_default() + LOGIN_LIFETIME;
    // random id so coturn's per user limit is per person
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
            // tcp for networks that block udp
            urls: vec![
                format!("turn:{host}:{PORT}?transport=udp"),
                format!("turn:{host}:{PORT}?transport=tcp"),
            ],
            username: Some(username),
            credential: Some(credential),
        },
    ]
}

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
        // checked with python's hmac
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
