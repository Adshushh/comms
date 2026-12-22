//! Cloudflare's relay (TURN), used before our own coturn when it's set up.
//!
//! It has machines in many cities, so people far from our server get a
//! shorter path. Cloudflare makes the logins: we ask with a secret key that
//! never leaves this server, and get back a username and password that expire
//! after a day.
//!
//! A background task fetches a login every hour and everyone who enters a
//! room is given the latest one, so joining never waits for Cloudflare. If a
//! fetch fails we forget the login, and people get our own coturn until
//! Cloudflare answers again.

use crate::protocol::IceServer;
use serde::Deserialize;
use std::sync::RwLock;
use std::time::Duration;

/// How long a login works. Refreshed hourly, so nobody gets one with less
/// than 23 hours left.
const LOGIN_SECONDS: u32 = 24 * 60 * 60;
const REFRESH_EVERY: Duration = Duration::from_secs(60 * 60);
const RETRY_AFTER: Duration = Duration::from_secs(60);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// The addresses we pass on, out of the eight Cloudflare lists (browsers get
/// slow with many): UDP is best for audio, then TCP, then TLS on port 443,
/// which looks like a normal website and gets through strict Wi-Fi.
const WANTED: [&str; 4] = [
    "stun:stun.cloudflare.com:3478",
    "turn:turn.cloudflare.com:3478?transport=udp",
    "turn:turn.cloudflare.com:3478?transport=tcp",
    "turns:turn.cloudflare.com:443?transport=tcp",
];

/// The latest login, or None: not set up, or Cloudflare isn't answering.
static LATEST: RwLock<Option<Vec<IceServer>>> = RwLock::new(None);

pub fn ice_servers() -> Option<Vec<IceServer>> {
    LATEST.read().unwrap().clone()
}

/// Start fetching logins, if `CF_TURN_KEY_ID` and `CF_TURN_KEY_TOKEN` are
/// set. Returns whether they are.
pub fn start() -> bool {
    let setting = |name| std::env::var(name).ok().filter(|v| !v.is_empty());
    let (Some(key_id), Some(token)) = (setting("CF_TURN_KEY_ID"), setting("CF_TURN_KEY_TOKEN"))
    else {
        return false;
    };
    // The encryption library for https. `ring` is small and quick to build,
    // which matters because the server compiles this itself.
    // It's marked deprecated for not resisting future quantum computers. All
    // we send is a relay key we can replace any time, so that's fine here.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    // ureq waits for the reply without letting other tasks run, so this gets
    // a thread of its own instead of a tokio task.
    std::thread::spawn(move || {
        loop {
            let login = fetch(&key_id, &token);
            let wait = match &login {
                Ok(_) => REFRESH_EVERY,
                Err(e) => {
                    tracing::warn!("no Cloudflare relay login, using our own relay: {e}");
                    RETRY_AFTER
                }
            };
            if login.is_ok() && ice_servers().is_none() {
                tracing::info!("Cloudflare relay ready");
            }
            *LATEST.write().unwrap() = login.ok();
            std::thread::sleep(wait);
        }
    });
    true
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Reply {
    ice_servers: Vec<IceServer>,
}

fn fetch(key_id: &str, token: &str) -> Result<Vec<IceServer>, String> {
    let url = format!(
        "https://rtc.live.cloudflare.com/v1/turn/keys/{key_id}/credentials/generate-ice-servers"
    );
    let reply: Reply = ureq::post(&url)
        .config()
        .timeout_global(Some(REQUEST_TIMEOUT))
        .build()
        .header("Authorization", format!("Bearer {token}"))
        .send_json(serde_json::json!({ "ttl": LOGIN_SECONDS }))
        .and_then(|mut r| r.body_mut().read_json())
        .map_err(|e| e.to_string())?;
    pick(reply)
}

/// Keep only the addresses we want. Err if no relay is among them.
fn pick(reply: Reply) -> Result<Vec<IceServer>, String> {
    let mut servers = reply.ice_servers;
    for server in &mut servers {
        server.urls.retain(|url| WANTED.contains(&url.as_str()));
    }
    servers.retain(|s| !s.urls.is_empty());
    if servers.iter().any(|s| s.credential.is_some()) {
        Ok(servers)
    } else {
        Err("the reply had no relay in it".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example from Cloudflare's documentation, shortened.
    const EXAMPLE: &str = r#"{"iceServers": [
        {"urls": ["stun:stun.cloudflare.com:3478", "stun:stun.cloudflare.com:443"]},
        {"urls": [
            "turn:turn.cloudflare.com:3478?transport=udp",
            "turn:turn.cloudflare.com:3478?transport=tcp",
            "turns:turn.cloudflare.com:5349?transport=tcp",
            "turn:turn.cloudflare.com:443?transport=udp",
            "turn:turn.cloudflare.com:80?transport=tcp",
            "turns:turn.cloudflare.com:443?transport=tcp"
        ], "username": "someone", "credential": "secret"}
    ]}"#;

    #[test]
    fn keeps_the_wanted_addresses_and_the_login() {
        let servers = pick(serde_json::from_str(EXAMPLE).unwrap()).unwrap();
        let urls: Vec<_> = servers.iter().flat_map(|s| &s.urls).collect();
        assert_eq!(urls, WANTED.iter().collect::<Vec<_>>());
        assert_eq!(servers[1].username.as_deref(), Some("someone"));
        assert_eq!(servers[1].credential.as_deref(), Some("secret"));
    }

    #[test]
    fn a_reply_without_a_relay_is_an_error() {
        let only_stun = r#"{"iceServers": [{"urls": ["stun:stun.cloudflare.com:3478"]}]}"#;
        assert!(pick(serde_json::from_str(only_stun).unwrap()).is_err());
        assert!(pick(serde_json::from_str(r#"{"iceServers": []}"#).unwrap()).is_err());
    }
}
