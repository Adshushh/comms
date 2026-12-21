//! Where rooms live: a dictionary in memory, `code -> Room`, plus the rules
//! for joining and leaving.
//!
//! Every connected client runs as its own task, and they all share this one
//! dictionary. A `Mutex` ("mutual exclusion") makes sure only one task touches
//! it at a time. Like Python's `threading.Lock`: you `lock()` it, use the data,
//! and it unlocks automatically at the end of the function.

use crate::protocol::{ErrorCode, IceServer, PeerId, PeerInfo, Pin, ServerMsg};
use rand::Rng;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use subtle::ConstantTimeEq;
use tokio::sync::mpsc;

/// 24 letters: A-Z without I and O (they look like 1 and 0).
const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
const CODE_LEN: usize = 5;
const MAX_NAME_CHARS: usize = 12;
/// Mesh limit: everyone connects to everyone, so keep rooms small.
pub const MAX_MEMBERS: usize = 8;

/// The sending end of a connection's "outbox": a queue of messages waiting to
/// be written to that person's WebSocket. Anyone holding it can drop a message
/// in; the connection's own task takes them out and sends them.
pub type Outbox = mpsc::Sender<ServerMsg>;

pub struct Member {
    pub id: PeerId,
    pub name: String,
    pub muted: bool,
    outbox: Outbox,
}

impl Member {
    fn info(&self) -> PeerInfo {
        PeerInfo {
            id: self.id,
            name: self.name.clone(),
            muted: self.muted,
        }
    }

    /// Queue a message for this member. `try_send` never waits: if their
    /// outbox is full (a stuck client), the message is dropped. The heartbeat
    /// will disconnect a truly dead client soon anyway.
    fn send(&self, msg: ServerMsg) {
        let _ = self.outbox.try_send(msg);
    }
}

pub struct Room {
    pin: Pin,
    host: PeerId,
    /// Oldest first, so the next host is simply `members[0]`.
    members: Vec<Member>,
    /// Set by the host: while true, nobody new can join.
    locked: bool,
}

impl Room {
    /// Send `msg` to everyone in the room except `except`.
    fn broadcast(&self, except: PeerId, msg: &ServerMsg) {
        for m in self.members.iter().filter(|m| m.id != except) {
            m.send(msg.clone());
        }
    }

    /// Take `id` out of the room and tell everyone else. If they were the
    /// host, the oldest remaining member takes over. Returns `false` if `id`
    /// wasn't in the room.
    fn remove(&mut self, id: PeerId) -> bool {
        let before = self.members.len();
        self.members.retain(|m| m.id != id); // keep everyone except `id`
        if self.members.len() == before {
            return false;
        }

        self.broadcast(id, &ServerMsg::PeerLeft { id });
        if self.host == id
            && let Some(oldest) = self.members.first()
        {
            self.host = oldest.id;
            self.broadcast(id, &ServerMsg::HostChanged { id: oldest.id });
            // The new host needs the PIN to invite people or reset it.
            oldest.send(ServerMsg::PinReset {
                pin: self.pin.clone(),
            });
        }
        true
    }

    /// `name`, or if someone in the room already has it, `name` with the
    /// first free number after it: ADESH → ADESH2 → ADESH3. The base is cut
    /// short if needed, so the result still fits in 12 characters.
    fn unique_name(&self, name: &str) -> String {
        let taken = |n: &str| self.members.iter().any(|m| m.name == n);
        if !taken(name) {
            return name.to_string();
        }
        (2..)
            .map(|n| {
                let suffix = n.to_string();
                let base: String = name.chars().take(MAX_NAME_CHARS - suffix.len()).collect();
                base + &suffix
            })
            .find(|candidate| !taken(candidate))
            .expect("a room has at most 8 people, so a free number always exists")
    }

    /// Replace the PIN with a different random one, and return it.
    fn new_pin(&mut self) -> Pin {
        let pin = loop {
            let pin = random_pin();
            if pin != self.pin {
                break pin;
            }
        };
        self.pin = pin.clone();
        pin
    }
}

/// All rooms, plus the peer id counter. One copy, shared by all connections.
#[derive(Default)]
pub struct Rooms {
    rooms: Mutex<HashMap<String, Room>>,
    /// Counter for handing out peer ids. "Atomic" means many tasks can
    /// increment it at once without a lock and still never get the same number.
    next_id: AtomicU64,
}

impl Rooms {
    /// A fresh id for a new connection: 1, 2, 3, ...
    pub fn new_peer_id(&self) -> PeerId {
        self.next_id.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Make a new room with `id` as its host and only member.
    /// Returns the room's code and PIN.
    pub fn create_room(&self, id: PeerId, name: String, outbox: Outbox) -> (String, Pin) {
        let mut rooms = self.rooms.lock().unwrap();

        // Pick random codes until we find one that isn't taken.
        // With ~8M possible codes this almost always succeeds first try.
        let code = loop {
            let candidate = random_code();
            if !rooms.contains_key(&candidate) {
                break candidate;
            }
        };
        let pin = random_pin();

        let room = Room {
            pin: pin.clone(),
            host: id,
            members: vec![Member {
                id,
                name,
                muted: false,
                outbox,
            }],
            locked: false,
        };
        rooms.insert(code.clone(), room);
        (code, pin)
    }

    /// Add `id` to room `code` if the PIN is right and there's space.
    /// Tells everyone already inside, and returns the `joined` reply for the
    /// newcomer (with the list of people already there).
    ///
    /// `Result<T, E>` is either `Ok(T)` (it worked) or `Err(E)` (why not).
    pub fn join(
        &self,
        code: &str,
        pin: &Pin,
        id: PeerId,
        name: String,
        outbox: Outbox,
    ) -> Result<ServerMsg, ErrorCode> {
        let mut rooms = self.rooms.lock().unwrap();

        // `?` means: if this is an error, return it right now.
        let room = rooms.get_mut(code).ok_or(ErrorCode::NotFound)?;
        if !pins_match(&room.pin, pin) {
            return Err(ErrorCode::BadPin);
        }
        // Checked after the PIN, so only people who know it learn it's locked.
        if room.locked {
            return Err(ErrorCode::LockedRoom);
        }
        if room.members.len() >= MAX_MEMBERS {
            return Err(ErrorCode::Full);
        }

        let name = room.unique_name(&name);
        let peers = room.members.iter().map(Member::info).collect();
        room.broadcast(
            id,
            &ServerMsg::PeerJoined {
                id,
                name: name.clone(),
            },
        );
        room.members.push(Member {
            id,
            name: name.clone(),
            muted: false,
            outbox,
        });

        Ok(ServerMsg::Joined {
            code: code.to_string(),
            id,
            name,
            host_id: room.host,
            peers,
            ice_servers: ice_servers(),
        })
    }

    /// Remove `id` from room `code`. Deletes the room if it's now empty,
    /// which frees its code for reuse.
    pub fn leave(&self, code: &str, id: PeerId) {
        let mut rooms = self.rooms.lock().unwrap();
        // `let ... else` = "if the room doesn't exist, just return".
        let Some(room) = rooms.get_mut(code) else {
            return;
        };
        room.remove(id);
        if room.members.is_empty() {
            rooms.remove(code);
        }
    }

    /// Pass a WebRTC setup message from `from` to `to`. Only works if both
    /// are in room `code`, so you can't message strangers in other rooms.
    pub fn relay(&self, code: &str, from: PeerId, to: PeerId, data: Value) {
        let rooms = self.rooms.lock().unwrap();
        let Some(room) = rooms.get(code) else { return };
        if from == to || !room.members.iter().any(|m| m.id == from) {
            return;
        }
        if let Some(target) = room.members.iter().find(|m| m.id == to) {
            target.send(ServerMsg::Signal { from, data });
        }
    }

    /// Record that `id` muted or unmuted, and tell everyone else.
    pub fn set_muted(&self, code: &str, id: PeerId, muted: bool) {
        let mut rooms = self.rooms.lock().unwrap();
        let Some(room) = rooms.get_mut(code) else {
            return;
        };
        let Some(member) = room.members.iter_mut().find(|m| m.id == id) else {
            return;
        };
        member.muted = muted;
        room.broadcast(id, &ServerMsg::PeerMuted { id, muted });
    }

    /// Host only: remove `target` from the room. The room also gets a new
    /// PIN, so they can't just rejoin with the old one. Returns the new PIN
    /// (for the host).
    pub fn kick(&self, code: &str, by: PeerId, target: PeerId) -> Result<Pin, ErrorCode> {
        let mut rooms = self.rooms.lock().unwrap();
        let room = rooms.get_mut(code).ok_or(ErrorCode::NotFound)?;
        if room.host != by || target == by {
            return Err(ErrorCode::BadRequest);
        }
        let member = room.members.iter().find(|m| m.id == target);
        let member = member.ok_or(ErrorCode::BadRequest)?;
        member.send(ServerMsg::Kicked);
        room.remove(target);
        Ok(room.new_pin())
    }

    /// Host only: mute `target` for everyone. The target is told (so their
    /// browser stops sending audio); everyone else sees them as muted. Only
    /// the target can unmute, with a normal `mute` message.
    pub fn force_mute(&self, code: &str, by: PeerId, target: PeerId) -> Result<(), ErrorCode> {
        let mut rooms = self.rooms.lock().unwrap();
        let room = rooms.get_mut(code).ok_or(ErrorCode::NotFound)?;
        if room.host != by || target == by {
            return Err(ErrorCode::BadRequest);
        }
        let member = room.members.iter_mut().find(|m| m.id == target);
        let member = member.ok_or(ErrorCode::BadRequest)?;
        member.muted = true;
        member.send(ServerMsg::ForceMuted);
        room.broadcast(
            target,
            &ServerMsg::PeerMuted {
                id: target,
                muted: true,
            },
        );
        Ok(())
    }

    /// Host only: lock or unlock the room, and tell everyone in it.
    pub fn set_locked(&self, code: &str, by: PeerId, locked: bool) -> Result<(), ErrorCode> {
        let mut rooms = self.rooms.lock().unwrap();
        let room = rooms.get_mut(code).ok_or(ErrorCode::NotFound)?;
        if room.host != by {
            return Err(ErrorCode::BadRequest);
        }
        room.locked = locked;
        for m in &room.members {
            m.send(ServerMsg::RoomLocked { locked });
        }
        Ok(())
    }

    /// Host only: give the room a new PIN. People already inside stay;
    /// only new joiners need the new PIN.
    pub fn reset_pin(&self, code: &str, by: PeerId) -> Result<Pin, ErrorCode> {
        let mut rooms = self.rooms.lock().unwrap();
        let room = rooms.get_mut(code).ok_or(ErrorCode::NotFound)?;
        if room.host != by {
            return Err(ErrorCode::BadRequest);
        }
        Ok(room.new_pin())
    }

    #[cfg(test)]
    fn room_count(&self) -> usize {
        self.rooms.lock().unwrap().len()
    }
}

/// Compare PINs in constant time: the check takes the same time whether the
/// first digit is wrong or the last one, so timing can't leak which digits
/// are right.
fn pins_match(a: &Pin, b: &Pin) -> bool {
    a.0.as_bytes().ct_eq(b.0.as_bytes()).into()
}

/// Servers the browser uses to find a network path to other peers.
/// For now a public STUN server; our own coturn (STUN + TURN, with
/// short-lived credentials) replaces this when we deploy.
pub fn ice_servers() -> Vec<IceServer> {
    vec![IceServer {
        urls: vec!["stun:stun.l.google.com:19302".into()],
        username: None,
        credential: None,
    }]
}

/// e.g. "KXMRP"
fn random_code() -> String {
    let mut rng = rand::rng();
    (0..CODE_LEN)
        .map(|_| CODE_ALPHABET[rng.random_range(0..CODE_ALPHABET.len())] as char)
        .collect()
}

/// e.g. "0427" (always 4 digits, leading zeros kept)
fn random_pin() -> Pin {
    let n = rand::rng().random_range(0..10_000);
    Pin(format!("{n:04}"))
}

/// Check a room code typed by a user. Lowercase is accepted and uppercased.
/// Returns `None` if it can't be a valid code.
pub fn normalize_code(raw: &str) -> Option<String> {
    let code = raw.trim().to_ascii_uppercase();
    let ok = code.len() == CODE_LEN && code.bytes().all(|b| CODE_ALPHABET.contains(&b));
    ok.then_some(code)
}

/// A PIN must be exactly 4 digits.
pub fn valid_pin(pin: &Pin) -> bool {
    pin.0.len() == 4 && pin.0.bytes().all(|b| b.is_ascii_digit())
}

/// Tidy a user-supplied username: keep only letters A-Z and digits 0-9,
/// uppercased (so "ad esh!" becomes "ADESH"), cap at 12 characters, and use
/// "GUEST" if nothing is left. The website does the same as you type; this is
/// the check that can't be skipped.
pub fn clean_name(raw: &str) -> String {
    let name: String = raw
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .take(MAX_NAME_CHARS)
        .collect();
    if name.is_empty() {
        "GUEST".to_string()
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake outbox for tests: returns the sender and the receiving end,
    /// so a test can check what a member was sent.
    fn outbox() -> (Outbox, mpsc::Receiver<ServerMsg>) {
        mpsc::channel(16)
    }

    #[test]
    fn code_is_five_allowed_letters() {
        for _ in 0..1000 {
            let code = random_code();
            assert_eq!(code.len(), 5);
            assert!(code.bytes().all(|b| CODE_ALPHABET.contains(&b)), "{code}");
        }
    }

    #[test]
    fn pin_is_four_digits() {
        for _ in 0..1000 {
            assert!(valid_pin(&random_pin()));
        }
    }

    #[test]
    fn codes_and_pins_are_validated() {
        assert_eq!(normalize_code(" kxmrp "), Some("KXMRP".into()));
        assert_eq!(normalize_code("KXMR"), None); // too short
        assert_eq!(normalize_code("KXMRO"), None); // O isn't allowed
        assert!(!valid_pin(&Pin("482".into())));
        assert!(!valid_pin(&Pin("48a1".into())));
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name(""), "GUEST");
        assert_eq!(clean_name("  !? "), "GUEST");
        assert_eq!(clean_name("  ana  "), "ANA");
        assert_eq!(clean_name("Ad esh_2!"), "ADESH2");
        assert_eq!(clean_name("A\nn\ta"), "ANA");
        assert_eq!(clean_name("Zoë"), "ZO"); // non-English letters are dropped
        assert_eq!(clean_name(&"x".repeat(50)).chars().count(), 12);
    }

    #[test]
    fn join_tells_existing_members() {
        let state = Rooms::default();
        let (host_box, mut host_inbox) = outbox();
        let (code, pin) = state.create_room(1, "Ana".into(), host_box);

        let reply = state
            .join(&code, &pin, 2, "Ben".into(), outbox().0)
            .unwrap();
        match reply {
            ServerMsg::Joined {
                id, host_id, peers, ..
            } => {
                assert_eq!((id, host_id), (2, 1));
                assert_eq!(peers.len(), 1);
                assert_eq!(peers[0].name, "Ana");
            }
            other => panic!("wrong reply: {other:?}"),
        }
        assert!(matches!(
            host_inbox.try_recv(),
            Ok(ServerMsg::PeerJoined { id: 2, .. })
        ));
    }

    #[test]
    fn join_errors() {
        let state = Rooms::default();
        let (code, pin) = state.create_room(1, "Ana".into(), outbox().0);

        let wrong = Pin(if pin.0 == "0000" { "1111" } else { "0000" }.into());
        let err = |r: Result<ServerMsg, ErrorCode>| r.unwrap_err();
        assert_eq!(
            err(state.join("ZZZZZ", &pin, 2, "B".into(), outbox().0)),
            ErrorCode::NotFound
        );
        assert_eq!(
            err(state.join(&code, &wrong, 2, "B".into(), outbox().0)),
            ErrorCode::BadPin
        );

        for id in 2..=8 {
            state.join(&code, &pin, id, "x".into(), outbox().0).unwrap();
        }
        assert_eq!(
            err(state.join(&code, &pin, 9, "B".into(), outbox().0)),
            ErrorCode::Full
        );
    }

    #[test]
    fn duplicate_names_get_numbered() {
        let state = Rooms::default();
        let (ana_box, mut ana_inbox) = outbox();
        let (code, pin) = state.create_room(1, "ANA".into(), ana_box);
        let name_of = |reply: ServerMsg| match reply {
            ServerMsg::Joined { name, .. } => name,
            other => panic!("wrong reply: {other:?}"),
        };
        let join = |id, name: &str| state.join(&code, &pin, id, name.into(), outbox().0);

        assert_eq!(name_of(join(2, "ANA").unwrap()), "ANA2");
        assert_eq!(name_of(join(3, "ANA").unwrap()), "ANA3");
        assert_eq!(name_of(join(4, "BEN").unwrap()), "BEN"); // free names stay as they are
        // Long names are cut so the number still fits in 12 characters.
        assert_eq!(name_of(join(5, "ABCDEFGHIJKL").unwrap()), "ABCDEFGHIJKL");
        assert_eq!(name_of(join(6, "ABCDEFGHIJKL").unwrap()), "ABCDEFGHIJK2");

        // Everyone else is told the numbered name too.
        assert!(matches!(
            ana_inbox.try_recv(),
            Ok(ServerMsg::PeerJoined { name, .. }) if name == "ANA2"
        ));
    }

    #[test]
    fn room_is_deleted_when_last_member_leaves() {
        let state = Rooms::default();
        let (code, _pin) = state.create_room(1, "Ana".into(), outbox().0);
        assert_eq!(state.room_count(), 1);

        state.leave(&code, 1);
        assert_eq!(state.room_count(), 0);
    }

    #[test]
    fn host_leaving_hands_over_to_oldest() {
        let state = Rooms::default();
        let (code, pin) = state.create_room(1, "Ana".into(), outbox().0);
        let (ben_box, mut ben_inbox) = outbox();
        state.join(&code, &pin, 2, "Ben".into(), ben_box).unwrap();
        state
            .join(&code, &pin, 3, "Cat".into(), outbox().0)
            .unwrap();
        while ben_inbox.try_recv().is_ok() {} // skip "Cat joined"

        state.leave(&code, 1); // the host leaves
        assert!(matches!(
            ben_inbox.try_recv(),
            Ok(ServerMsg::PeerLeft { id: 1 })
        ));
        assert!(matches!(
            ben_inbox.try_recv(),
            Ok(ServerMsg::HostChanged { id: 2 })
        ));
        // The new host is told the PIN.
        assert!(matches!(
            ben_inbox.try_recv(),
            Ok(ServerMsg::PinReset { pin: p }) if p == pin
        ));
    }

    #[test]
    fn signals_only_reach_the_same_room() {
        let state = Rooms::default();
        let (code, pin) = state.create_room(1, "Ana".into(), outbox().0);
        let (ben_box, mut ben_inbox) = outbox();
        state.join(&code, &pin, 2, "Ben".into(), ben_box).unwrap();
        let (other_code, _) = state.create_room(3, "Eve".into(), outbox().0);

        state.relay(&code, 1, 2, serde_json::json!({"sdp": "x"}));
        assert!(matches!(
            ben_inbox.try_recv(),
            Ok(ServerMsg::Signal { from: 1, .. })
        ));

        // Eve is in another room: her message must not reach Ben.
        state.relay(&other_code, 3, 2, serde_json::json!({"sdp": "x"}));
        state.relay(&code, 3, 2, serde_json::json!({"sdp": "x"}));
        assert!(ben_inbox.try_recv().is_err());
    }

    #[test]
    fn mute_is_broadcast() {
        let state = Rooms::default();
        let (ana_box, mut ana_inbox) = outbox();
        let (code, pin) = state.create_room(1, "Ana".into(), ana_box);
        state
            .join(&code, &pin, 2, "Ben".into(), outbox().0)
            .unwrap();
        ana_inbox.try_recv().unwrap(); // skip "Ben joined"

        state.set_muted(&code, 2, true);
        assert!(matches!(
            ana_inbox.try_recv(),
            Ok(ServerMsg::PeerMuted { id: 2, muted: true })
        ));
    }

    #[test]
    fn only_host_can_kick() {
        let state = Rooms::default();
        let (code, pin) = state.create_room(1, "Ana".into(), outbox().0);
        let (ben_box, mut ben_inbox) = outbox();
        state.join(&code, &pin, 2, "Ben".into(), ben_box).unwrap();

        assert_eq!(state.kick(&code, 2, 1), Err(ErrorCode::BadRequest)); // Ben isn't host
        let new_pin = state.kick(&code, 1, 2).unwrap();
        assert!(matches!(ben_inbox.try_recv(), Ok(ServerMsg::Kicked)));
        assert_eq!(state.kick(&code, 1, 2), Err(ErrorCode::BadRequest)); // already gone

        // Kicking changed the PIN: Ben can't come back with the old one.
        assert_ne!(new_pin, pin);
        let rejoin = |p| state.join(&code, p, 3, "Ben".into(), outbox().0);
        assert_eq!(rejoin(&pin).unwrap_err(), ErrorCode::BadPin);
        assert!(rejoin(&new_pin).is_ok());
    }

    #[test]
    fn host_can_mute_others_for_everyone() {
        let state = Rooms::default();
        let (ana_box, mut ana_inbox) = outbox();
        let (code, pin) = state.create_room(1, "Ana".into(), ana_box);
        let (ben_box, mut ben_inbox) = outbox();
        state.join(&code, &pin, 2, "Ben".into(), ben_box).unwrap();
        let (cat_box, mut cat_inbox) = outbox();
        state.join(&code, &pin, 3, "Cat".into(), cat_box).unwrap();
        while ana_inbox.try_recv().is_ok() {}
        while ben_inbox.try_recv().is_ok() {}

        // Not the host, or muting yourself this way: refused.
        assert_eq!(state.force_mute(&code, 2, 3), Err(ErrorCode::BadRequest));
        assert_eq!(state.force_mute(&code, 1, 1), Err(ErrorCode::BadRequest));

        assert_eq!(state.force_mute(&code, 1, 3), Ok(()));
        assert!(matches!(cat_inbox.try_recv(), Ok(ServerMsg::ForceMuted)));
        for inbox in [&mut ana_inbox, &mut ben_inbox] {
            assert!(matches!(
                inbox.try_recv(),
                Ok(ServerMsg::PeerMuted { id: 3, muted: true })
            ));
        }

        // Cat unmutes herself the normal way.
        state.set_muted(&code, 3, false);
        assert!(matches!(
            ana_inbox.try_recv(),
            Ok(ServerMsg::PeerMuted {
                id: 3,
                muted: false
            })
        ));
    }

    #[test]
    fn locked_room_turns_away_newcomers() {
        let state = Rooms::default();
        let (ana_box, mut ana_inbox) = outbox();
        let (code, pin) = state.create_room(1, "Ana".into(), ana_box);
        let (ben_box, mut ben_inbox) = outbox();
        state.join(&code, &pin, 2, "Ben".into(), ben_box).unwrap();
        ana_inbox.try_recv().unwrap(); // skip "Ben joined"

        assert_eq!(state.set_locked(&code, 2, true), Err(ErrorCode::BadRequest)); // not host
        assert_eq!(state.set_locked(&code, 1, true), Ok(()));
        for inbox in [&mut ana_inbox, &mut ben_inbox] {
            assert!(matches!(
                inbox.try_recv(),
                Ok(ServerMsg::RoomLocked { locked: true })
            ));
        }

        let join = |p| state.join(&code, p, 3, "Cat".into(), outbox().0);
        let wrong = Pin(if pin.0 == "0000" { "1111" } else { "0000" }.into());
        assert_eq!(join(&pin).unwrap_err(), ErrorCode::LockedRoom);
        assert_eq!(join(&wrong).unwrap_err(), ErrorCode::BadPin); // PIN still checked first

        state.set_locked(&code, 1, false).unwrap();
        assert!(join(&pin).is_ok());
    }

    #[test]
    fn reset_pin_locks_out_old_pin() {
        let state = Rooms::default();
        let (code, old_pin) = state.create_room(1, "Ana".into(), outbox().0);
        state
            .join(&code, &old_pin, 2, "Ben".into(), outbox().0)
            .unwrap();

        assert_eq!(state.reset_pin(&code, 2), Err(ErrorCode::BadRequest)); // not host
        let new_pin = state.reset_pin(&code, 1).unwrap();
        assert_ne!(new_pin, old_pin);

        let join = |pin| state.join(&code, pin, 3, "Cat".into(), outbox().0);
        assert_eq!(join(&old_pin).unwrap_err(), ErrorCode::BadPin);
        assert!(join(&new_pin).is_ok());
    }

    #[test]
    fn peer_ids_are_unique() {
        let state = Rooms::default();
        assert_ne!(state.new_peer_id(), state.new_peer_id());
    }
}
