// all the json messages. client/src/lib/protocol.ts has to match this

use serde::{Deserialize, Serialize};
use serde_json::Value;
use serde_json::value::RawValue;
use std::fmt;

pub type PeerId = u64;

// own type so the pin never gets printed in logs
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Pin(pub String);

impl fmt::Debug for Pin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Pin(****)")
    }
}

// lets you back into your seat without the pin
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Ticket(pub String);

impl fmt::Debug for Ticket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Ticket(****)")
    }
}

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
        #[serde(default)]
        ask: bool,
    },
    Join {
        code: String,
        pin: Pin,
        #[serde(default)]
        name: String,
    },
    // we never look inside data, just pass it on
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
    // host only, they have to unmute themselves
    ForceMute {
        id: PeerId,
    },
    ResetPin,
    // host only
    Lock {
        locked: bool,
    },
    // host only
    SetAsk {
        ask: bool,
    },
    // host only
    AnswerKnock {
        id: PeerId,
        allow: bool,
    },
    Rejoin {
        code: String,
        ticket: Ticket,
    },
    Leave,
}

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
        ice_servers: Vec<IceServer>,
        ticket: Ticket,
    },
    // reply to join and rejoin
    Joined {
        code: String,
        id: PeerId,
        host_id: PeerId,
        peers: Vec<PeerInfo>,
        ice_servers: Vec<IceServer>,
        ticket: Ticket,
        muted: bool,
        locked: bool,
        ask: bool,
    },
    // host has to approve. doesn't say anything about the room
    Waiting,
    // sent to the host
    Knock {
        id: PeerId,
        name: String,
    },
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
    // RawValue because a parsed Value uses way more memory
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
    ForceMuted,
    RoomLocked {
        locked: bool,
    },
    RoomAsk {
        ask: bool,
    },
    // room was opened in another tab
    Replaced,
}

#[derive(Debug, Clone, Serialize)]
pub struct PeerInfo {
    pub id: PeerId,
    pub name: String,
    pub muted: bool,
}

// same shape as RTCIceServer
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
    Refused,
    NoAnswer,
    // too many wrong pins
    Locked,
    // host locked the room
    LockedRoom,
    NameTaken,
    Full,
    RateLimited,
    BadRequest,
}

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
