//! The JSON messages that travel over the WebSocket.
//!
//! `serde` generates the JSON <-> Rust conversion from these type definitions,
//! so the protocol is described in exactly one place. The attributes control
//! the JSON shape:
//!   - `tag = "type"` puts the variant name in a `"type"` field:
//!     `{"type":"join", ...}` (an "internally tagged" enum).
//!   - `rename_all = "kebab-case"` maps `ResetPin` -> `"reset-pin"`.
//!   - `rename_all_fields = "camelCase"` maps `host_id` -> `"hostId"`.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use serde_json::value::RawValue;
use std::fmt;

/// Each connection gets a numeric id, unique for the server's lifetime.
pub type PeerId = u64;

/// A room PIN. Wrapped in its own type (a "newtype") so its `Debug` output is
/// redacted: logging a whole message can never leak a PIN by accident.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)] // in JSON it's just the plain string
pub struct Pin(pub String);

impl fmt::Debug for Pin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Pin(****)")
    }
}

/// A secret that lets you take your seat back after a dropped connection
/// (or move it to another tab) without the PIN. Like a coat-check ticket:
/// whoever shows it gets the seat. Redacted in logs, like the PIN.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Ticket(pub String);

impl fmt::Debug for Ticket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Ticket(****)")
    }
}

/// Messages the browser sends to the server.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum ClientMsg {
    Create {
        #[serde(default)]
        name: String,
        /// Start with "ask to join" on (see `SetAsk`).
        #[serde(default)]
        ask: bool,
    },
    Join {
        code: String,
        pin: Pin,
        #[serde(default)]
        name: String,
    },
    /// WebRTC setup data (`{sdp}` or `{candidate}`) for one other peer.
    /// The server never looks inside `data`; it only relays it.
    Signal {
        to: PeerId,
        data: Value,
    },
    Mute {
        muted: bool,
    },
    Kick {
        id: PeerId,
    },
    /// Host only: mute someone for the whole room. Only they can unmute.
    ForceMute {
        id: PeerId,
    },
    ResetPin,
    /// Host only: stop (or allow) new people joining, even with the PIN.
    Lock {
        locked: bool,
    },
    /// Host only: must newcomers with the right PIN be let in by the host?
    SetAsk {
        ask: bool,
    },
    /// Host only: let someone who's waiting in, or turn them away.
    AnswerKnock {
        id: PeerId,
        allow: bool,
    },
    /// Take your seat back (same id, name and host status) with your ticket.
    Rejoin {
        code: String,
        ticket: Ticket,
    },
    Leave,
}

/// Messages the server sends to the browser.
/// `Clone` so one message can be copied into several people's outboxes.
#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum ServerMsg {
    Created {
        code: String,
        pin: Pin,
        id: PeerId,
        /// The creator needs these too, to connect to people who join later.
        ice_servers: Vec<IceServer>,
        ticket: Ticket,
    },
    /// Reply to `join`, and to `rejoin` (then `muted` and `locked` may be true).
    Joined {
        code: String,
        id: PeerId,
        host_id: PeerId,
        peers: Vec<PeerInfo>,
        ice_servers: Vec<IceServer>,
        ticket: Ticket,
        /// Your own mute state (it's kept across a rejoin).
        muted: bool,
        locked: bool,
        ask: bool,
    },
    /// Reply to `join` when the host has to let you in first. Later comes
    /// `joined`, or an error. Says nothing about the room or who's in it.
    Waiting,
    /// To the host: someone with the right PIN is asking to join.
    Knock {
        id: PeerId,
        name: String,
    },
    /// To the host: that person is no longer waiting (let in, turned away,
    /// or gave up).
    KnockGone {
        id: PeerId,
    },
    Error {
        error: ErrorCode,
    },
    PeerJoined {
        id: PeerId,
        name: String,
    },
    PeerLeft {
        id: PeerId,
    },
    PeerMuted {
        id: PeerId,
        muted: bool,
    },
    /// `RawValue` = JSON kept as plain text. While a message waits in an
    /// outbox it takes no more memory than its length; as a parsed `Value`,
    /// a list like `[0,0,0,...]` would take 16 times that.
    Signal {
        from: PeerId,
        data: Box<RawValue>,
    },
    HostChanged {
        id: PeerId,
    },
    PinReset {
        pin: Pin,
    },
    Kicked,
    /// Sent to someone the host muted, so their browser turns the mic off.
    ForceMuted,
    /// The host locked or unlocked the room. Sent to everyone in it.
    RoomLocked {
        locked: bool,
    },
    /// The host turned "ask to join" on or off. Sent to everyone in the room.
    RoomAsk {
        ask: bool,
    },
    /// Your seat was taken over with your ticket (you opened the room in
    /// another tab). This connection is no longer in the room.
    Replaced,
}

#[derive(Debug, Clone, Serialize)]
pub struct PeerInfo {
    pub id: PeerId,
    pub name: String,
    pub muted: bool,
}

/// Same shape as the browser's `RTCIceServer`, so the client can pass it
/// straight to `new RTCPeerConnection({ iceServers })`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IceServer {
    pub urls: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    NotFound,
    BadPin,
    /// The host turned you away.
    Refused,
    /// You asked to join and the host didn't answer in time.
    NoAnswer,
    /// Too many wrong PINs from this address: wait a few minutes.
    Locked,
    /// The host locked the room: nobody new can join.
    LockedRoom,
    /// Someone in the room already has this username.
    NameTaken,
    Full,
    RateLimited,
    BadRequest,
}

// `cargo test` compiles and runs this module; normal builds skip it.
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_join() {
        let msg: ClientMsg =
            serde_json::from_str(r#"{"type":"join","code":"KXMRP","pin":"4821","name":"Ana"}"#)
                .unwrap();
        match msg {
            ClientMsg::Join { code, pin, name } => {
                assert_eq!(code, "KXMRP");
                assert_eq!(pin, Pin("4821".into()));
                assert_eq!(name, "Ana");
            }
            other => panic!("wrong variant: {other:?}"),
        }
    }

    #[test]
    fn parses_kebab_case_type_and_missing_name() {
        let msg: ClientMsg = serde_json::from_str(r#"{"type":"reset-pin"}"#).unwrap();
        assert!(matches!(msg, ClientMsg::ResetPin));

        let msg: ClientMsg = serde_json::from_str(r#"{"type":"create"}"#).unwrap();
        assert!(matches!(msg, ClientMsg::Create { name, ask: false } if name.is_empty()));
    }

    #[test]
    fn rejects_unknown_or_malformed() {
        assert!(serde_json::from_str::<ClientMsg>(r#"{"type":"explode"}"#).is_err());
        assert!(serde_json::from_str::<ClientMsg>(r#"{"type":"join","code":"KXMRP"}"#).is_err());
        assert!(serde_json::from_str::<ClientMsg>("not json").is_err());
    }

    #[test]
    fn serializes_joined_with_camel_case() {
        let msg = ServerMsg::Joined {
            code: "KXMRP".into(),
            id: 2,
            host_id: 1,
            peers: vec![PeerInfo {
                id: 1,
                name: "Ana".into(),
                muted: false,
            }],
            ice_servers: vec![IceServer {
                urls: vec!["stun:stun.example.com:3478".into()],
                username: None,
                credential: None,
            }],
            ticket: Ticket("t0k3n".into()),
            muted: false,
            locked: false,
            ask: false,
        };
        assert_eq!(
            serde_json::to_value(&msg).unwrap(),
            json!({
                "type": "joined",
                "code": "KXMRP",
                "id": 2,
                "hostId": 1,
                "peers": [{"id": 1, "name": "Ana", "muted": false}],
                "iceServers": [{"urls": ["stun:stun.example.com:3478"]}],
                "ticket": "t0k3n",
                "muted": false,
                "locked": false, "ask": false
            })
        );
    }

    #[test]
    fn serializes_error_code() {
        let msg = ServerMsg::Error {
            error: ErrorCode::BadPin,
        };
        assert_eq!(
            serde_json::to_string(&msg).unwrap(),
            r#"{"type":"error","error":"BAD_PIN"}"#
        );
    }

    #[test]
    fn serializes_new_host_messages() {
        let msg = ServerMsg::RoomLocked { locked: true };
        assert_eq!(
            serde_json::to_string(&msg).unwrap(),
            r#"{"type":"room-locked","locked":true}"#
        );
        let msg = ServerMsg::Error {
            error: ErrorCode::LockedRoom,
        };
        assert_eq!(
            serde_json::to_string(&msg).unwrap(),
            r#"{"type":"error","error":"LOCKED_ROOM"}"#
        );
        let msg: ClientMsg = serde_json::from_str(r#"{"type":"force-mute","id":3}"#).unwrap();
        assert!(matches!(msg, ClientMsg::ForceMute { id: 3 }));
    }

    #[test]
    fn debug_output_hides_pin() {
        let msg = ClientMsg::Join {
            code: "KXMRP".into(),
            pin: Pin("4821".into()),
            name: "".into(),
        };
        let printed = format!("{msg:?}");
        assert!(!printed.contains("4821"), "PIN leaked: {printed}");

        let msg = ClientMsg::Rejoin {
            code: "KXMRP".into(),
            ticket: Ticket("s3cret".into()),
        };
        let printed = format!("{msg:?}");
        assert!(!printed.contains("s3cret"), "ticket leaked: {printed}");
    }

    #[test]
    fn parses_rejoin_and_serializes_replaced() {
        let msg: ClientMsg =
            serde_json::from_str(r#"{"type":"rejoin","code":"KXMRP","ticket":"abc"}"#).unwrap();
        assert!(matches!(msg, ClientMsg::Rejoin { ticket, .. } if ticket == Ticket("abc".into())));
        assert_eq!(
            serde_json::to_string(&ServerMsg::Replaced).unwrap(),
            r#"{"type":"replaced"}"#
        );
    }
}
