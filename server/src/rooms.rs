// all the rooms, kept in memory

use crate::protocol::{ErrorCode, IceServer, PeerId, PeerInfo, Pin, ServerMsg, Ticket};
use rand::Rng;
use serde_json::value::RawValue;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;
use tokio::sync::mpsc;

// no I or O, they look like 1 and 0
const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
const CODE_LEN: usize = 5;
const MAX_NAME_CHARS: usize = 12;
// everyone connects to everyone so keep it small
pub const MAX_MEMBERS: usize = 8;
// chrome can slow background tabs to one timer a minute, so don't go below 60
pub const REJOIN_GRACE: Duration = Duration::from_secs(60);
// across all ips, so a botnet can't split up the 10000 pins
const ROOM_WRONG_PINS: u32 = 30;
const ROOM_WRONG_PINS_WINDOW: Duration = Duration::from_secs(10 * 60);

const MAX_WAITING: usize = 8;
pub const WAIT_LIMIT: Duration = Duration::from_secs(3 * 60);

// messages waiting to be sent to one person
pub type Outbox = mpsc::Sender<ServerMsg>;

pub struct Member {
    pub id: PeerId,
    pub name: String,
    pub muted: bool,
    outbox: Outbox,
    ticket: Ticket,
    // set when their connection drops
    away_since: Option<Instant>,
}

impl Member {
    fn info(&self) -> PeerInfo {
        PeerInfo {
            id: self.id,
            name: self.name.clone(),
            muted: self.muted,
        }
    }

    // never waits, drops the message if the outbox is full
    fn send(&self, msg: ServerMsg) {
        let _ = self.outbox.try_send(msg);
    }
}

// has the right pin but the host hasn't let them in yet
struct Waiting {
    id: PeerId,
    name: String,
    outbox: Outbox,
    since: Instant,
}

impl Waiting {
    fn turn_away(&self, error: ErrorCode) {
        let _ = self.outbox.try_send(ServerMsg::Error { error });
    }
}

pub struct Room {
    pin: Pin,
    host: PeerId,
    // oldest first
    members: Vec<Member>,
    locked: bool,
    ask: bool,
    waiting: Vec<Waiting>,
    // host who dropped, gets it back if they return in time
    returning_host: Option<PeerId>,
    wrong_pins: u32,
    wrong_pins_since: Instant,
}

impl Room {
    fn broadcast(&self, except: PeerId, msg: &ServerMsg) {
        for m in self.members.iter().filter(|m| m.id != except) {
            m.send(msg.clone());
        }
    }

    fn remove(&mut self, id: PeerId) -> bool {
        let before = self.members.len();
        self.members.retain(|m| m.id != id);
        if self.members.len() == before {
            return false;
        }

        self.broadcast(id, &ServerMsg::PeerLeft { id });
        if self.returning_host == Some(id) {
            self.returning_host = None;
        }
        if self.host == id {
            // someone connected if possible, otherwise the oldest seat
            let next = self
                .oldest_connected(id)
                .or_else(|| self.members.first().map(|m| m.id));
            if let Some(next) = next {
                self.make_host(next);
            }
        }
        true
    }

    fn oldest_connected(&self, except: PeerId) -> Option<PeerId> {
        self.members
            .iter()
            .find(|m| m.id != except && m.away_since.is_none())
            .map(|m| m.id)
    }

    fn make_host(&mut self, id: PeerId) {
        self.host = id;
        self.broadcast(id, &ServerMsg::HostChanged { id });
        if let Some(m) = self.members.iter().find(|m| m.id == id) {
            m.send(ServerMsg::HostChanged { id });
            m.send(ServerMsg::PinReset {
                pin: self.pin.clone(),
            });
        }
        self.show_waiting();
    }

    fn send_host(&self, msg: ServerMsg) {
        if let Some(host) = self.members.iter().find(|m| m.id == self.host) {
            host.send(msg);
        }
    }

    // for a new host or one who just came back
    fn show_waiting(&self) {
        for w in &self.waiting {
            self.send_host(ServerMsg::Knock {
                id: w.id,
                name: w.name.clone(),
            });
        }
    }

    fn stop_waiting(&mut self, id: PeerId) -> Option<Waiting> {
        let at = self.waiting.iter().position(|w| w.id == id)?;
        self.send_host(ServerMsg::KnockGone { id });
        Some(self.waiting.remove(at))
    }

    fn turn_everyone_away(&mut self, error: ErrorCode) {
        for w in std::mem::take(&mut self.waiting) {
            self.send_host(ServerMsg::KnockGone { id: w.id });
            w.turn_away(error);
        }
    }

    // names are unique in a room. if the person with that name has dropped it's
    // probably them again, so give them the seat (but not host, can't be sure)
    fn check_space(&self, name: &str) -> Result<Option<PeerId>, ErrorCode> {
        let replaces = match self.members.iter().find(|m| m.name == name) {
            Some(m) if m.away_since.is_none() => return Err(ErrorCode::NameTaken),
            old => old.map(|m| m.id),
        };
        if self.members.len() - usize::from(replaces.is_some()) >= MAX_MEMBERS {
            return Err(ErrorCode::Full);
        }
        Ok(replaces)
    }

    fn seat(
        &mut self,
        code: &str,
        id: PeerId,
        name: String,
        outbox: Outbox,
    ) -> Result<ServerMsg, ErrorCode> {
        let replaces = self.check_space(&name)?;
        let joined = ServerMsg::PeerJoined {
            id,
            name: name.clone(),
        };
        let ticket = random_ticket();
        self.members.push(Member {
            id,
            name,
            muted: false,
            outbox,
            ticket: ticket.clone(),
            away_since: None,
        });
        // remove the old seat after adding the new one so host passes on properly
        if let Some(old) = replaces {
            self.remove(old);
        }
        self.broadcast(id, &joined);
        let peers = self
            .members
            .iter()
            .filter(|m| m.id != id)
            .map(Member::info)
            .collect();
        Ok(ServerMsg::Joined {
            code: code.to_string(),
            id,
            host_id: self.host,
            peers,
            ice_servers: ice_servers(),
            ticket,
            muted: false,
            locked: self.locked,
            ask: self.ask,
        })
    }

    fn admit(&mut self, code: &str, id: PeerId) -> Result<(), ErrorCode> {
        let w = self.waiting.iter().find(|w| w.id == id);
        let w = w.ok_or(ErrorCode::BadRequest)?;
        let (name, outbox) = (w.name.clone(), w.outbox.clone());
        match self.seat(code, id, name, outbox.clone()) {
            Ok(joined) => {
                self.stop_waiting(id);
                // has to be the first thing they get
                let _ = outbox.try_send(joined);
                Ok(())
            }
            Err(ErrorCode::Full) => Err(ErrorCode::Full),
            Err(e) => {
                if let Some(w) = self.stop_waiting(id) {
                    w.turn_away(e);
                }
                Err(e)
            }
        }
    }

    // too many wrong tries from everyone = new pin
    fn wrong_pin(&mut self, now: Instant) {
        if now.duration_since(self.wrong_pins_since) >= ROOM_WRONG_PINS_WINDOW {
            self.wrong_pins = 0;
            self.wrong_pins_since = now;
        }
        self.wrong_pins += 1;
        if self.wrong_pins >= ROOM_WRONG_PINS {
            self.wrong_pins = 0;
            self.wrong_pins_since = now;
            let pin = self.new_pin();
            if let Some(host) = self.members.iter().find(|m| m.id == self.host) {
                host.send(ServerMsg::PinReset { pin });
            }
        }
    }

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

#[derive(Default)]
pub struct Rooms {
    rooms: Mutex<HashMap<String, Room>>,
    next_id: AtomicU64,
}

impl Rooms {
    pub fn new_peer_id(&self) -> PeerId {
        self.next_id.fetch_add(1, Ordering::Relaxed) + 1
    }

    #[cfg(test)]
    pub fn create_room(&self, id: PeerId, name: String, outbox: Outbox) -> (String, Pin, Ticket) {
        self.create_room_asking(id, name, outbox, false)
    }

    pub fn create_room_asking(
        &self,
        id: PeerId,
        name: String,
        outbox: Outbox,
        ask: bool,
    ) -> (String, Pin, Ticket) {
        let mut rooms = self.rooms.lock().unwrap();

        let code = loop {
            let candidate = random_code();
            if !rooms.contains_key(&candidate) {
                break candidate;
            }
        };
        let pin = random_pin();
        let ticket = random_ticket();

        let room = Room {
            pin: pin.clone(),
            host: id,
            members: vec![Member {
                id,
                name,
                muted: false,
                outbox,
                ticket: ticket.clone(),
                away_since: None,
            }],
            locked: false,
            ask,
            waiting: Vec::new(),
            returning_host: None,
            wrong_pins: 0,
            wrong_pins_since: Instant::now(),
        };
        rooms.insert(code.clone(), room);
        (code, pin, ticket)
    }

    #[cfg(test)]
    pub fn join(
        &self,
        code: &str,
        pin: &Pin,
        id: PeerId,
        name: String,
        outbox: Outbox,
    ) -> Result<ServerMsg, ErrorCode> {
        self.join_at(code, pin, id, name, outbox, Instant::now())
    }

    // time is passed in for the tests
    pub fn join_at(
        &self,
        code: &str,
        pin: &Pin,
        id: PeerId,
        name: String,
        outbox: Outbox,
        now: Instant,
    ) -> Result<ServerMsg, ErrorCode> {
        let mut rooms = self.rooms.lock().unwrap();

        let room = rooms.get_mut(code).ok_or(ErrorCode::NotFound)?;
        if !pins_match(&room.pin, pin) {
            room.wrong_pin(now);
            return Err(ErrorCode::BadPin);
        }
        // after the pin check so strangers can't tell if it's locked
        if room.locked {
            return Err(ErrorCode::LockedRoom);
        }
        if !room.ask {
            return room.seat(code, id, name, outbox);
        }
        // tell them now if it can't work anyway
        room.check_space(&name)?;
        if room.waiting.iter().any(|w| w.name == name) {
            return Err(ErrorCode::NameTaken);
        }
        if room.waiting.len() >= MAX_WAITING {
            return Err(ErrorCode::RateLimited);
        }
        room.send_host(ServerMsg::Knock {
            id,
            name: name.clone(),
        });
        room.waiting.push(Waiting {
            id,
            name,
            outbox,
            since: now,
        });
        Ok(ServerMsg::Waiting)
    }

    // skips the pin and the lock since they're already a member
    pub fn rejoin(
        &self,
        code: &str,
        ticket: &Ticket,
        outbox: Outbox,
    ) -> Result<(ServerMsg, PeerId), ErrorCode> {
        let mut rooms = self.rooms.lock().unwrap();
        let room = rooms.get_mut(code).ok_or(ErrorCode::NotFound)?;
        let member = room
            .members
            .iter_mut()
            .find(|m| tickets_match(&m.ticket, ticket))
            .ok_or(ErrorCode::NotFound)?;

        // goes nowhere if the old connection is gone
        member.send(ServerMsg::Replaced);
        member.outbox = outbox;
        member.away_since = None;
        let (id, muted) = (member.id, member.muted);
        let host_away = room
            .members
            .iter()
            .any(|m| m.id == room.host && m.away_since.is_some());
        if room.returning_host == Some(id) {
            room.returning_host = None;
            room.host = id;
            room.broadcast(id, &ServerMsg::HostChanged { id });
        } else if host_away {
            // everyone dropped and we're back before the host
            room.returning_host.get_or_insert(room.host);
            room.host = id;
            room.broadcast(id, &ServerMsg::HostChanged { id });
        }
        let member = room
            .members
            .iter()
            .find(|m| m.id == id)
            .expect("just found");
        if room.host == id {
            // pin might have changed while they were away
            member.send(ServerMsg::PinReset {
                pin: room.pin.clone(),
            });
            room.show_waiting();
        }

        let peers = room
            .members
            .iter()
            .filter(|m| m.id != id)
            .map(Member::info)
            .collect();
        let reply = ServerMsg::Joined {
            code: code.to_string(),
            id,
            host_id: room.host,
            peers,
            ice_servers: ice_servers(),
            ticket: ticket.clone(),
            muted,
            locked: room.locked,
            ask: room.ask,
        };
        Ok((reply, id))
    }

    // keep the seat for a while. checks the outbox because they might
    // have already rejoined on a new connection
    pub fn disconnect(&self, code: &str, id: PeerId, outbox: &Outbox, now: Instant) {
        let mut rooms = self.rooms.lock().unwrap();
        let Some(room) = rooms.get_mut(code) else {
            return;
        };
        room.stop_waiting(id);
        if let Some(m) = room.members.iter_mut().find(|m| m.id == id)
            && m.outbox.same_channel(outbox)
        {
            m.away_since = Some(now);
            // someone else is host until they come back
            if room.host == id
                && let Some(next) = room.oldest_connected(id)
            {
                // keep the first host if the stand-in drops too
                room.returning_host.get_or_insert(id);
                room.make_host(next);
            }
        }
    }

    pub fn sweep(&self, now: Instant) {
        let mut rooms = self.rooms.lock().unwrap();
        for room in rooms.values_mut() {
            let gone: Vec<PeerId> = room
                .members
                .iter()
                .filter(|m| m.away_since.is_some_and(|t| now - t >= REJOIN_GRACE))
                .map(|m| m.id)
                .collect();
            for id in gone {
                room.remove(id);
            }
            let bored: Vec<PeerId> = room
                .waiting
                .iter()
                .filter(|w| now.saturating_duration_since(w.since) >= WAIT_LIMIT)
                .map(|w| w.id)
                .collect();
            for id in bored {
                if let Some(w) = room.stop_waiting(id) {
                    w.turn_away(ErrorCode::NoAnswer);
                }
            }
            if room.members.is_empty() {
                room.turn_everyone_away(ErrorCode::NotFound);
            }
        }
        rooms.retain(|_, room| !room.members.is_empty());
    }

    pub fn leave(&self, code: &str, id: PeerId) {
        let mut rooms = self.rooms.lock().unwrap();
        let Some(room) = rooms.get_mut(code) else {
            return;
        };
        room.stop_waiting(id);
        room.remove(id);
        if room.members.is_empty() {
            room.turn_everyone_away(ErrorCode::NotFound);
            rooms.remove(code);
        }
    }

    // both have to be in the same room
    pub fn relay(&self, code: &str, from: PeerId, to: PeerId, data: Box<RawValue>) {
        let rooms = self.rooms.lock().unwrap();
        let Some(room) = rooms.get(code) else { return };
        if from == to || !room.members.iter().any(|m| m.id == from) {
            return;
        }
        if let Some(target) = room.members.iter().find(|m| m.id == to) {
            target.send(ServerMsg::Signal { from, data });
        }
    }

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

    // also changes the pin so they can't come straight back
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

    // only they can unmute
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

    // turning it off lets everyone waiting in
    pub fn set_ask(&self, code: &str, by: PeerId, ask: bool) -> Result<(), ErrorCode> {
        let mut rooms = self.rooms.lock().unwrap();
        let room = rooms.get_mut(code).ok_or(ErrorCode::NotFound)?;
        if room.host != by {
            return Err(ErrorCode::BadRequest);
        }
        room.ask = ask;
        for m in &room.members {
            m.send(ServerMsg::RoomAsk { ask });
        }
        if !ask {
            let ids: Vec<PeerId> = room.waiting.iter().map(|w| w.id).collect();
            for id in ids {
                let _ = room.admit(code, id);
            }
            // no space for these
            room.turn_everyone_away(ErrorCode::Full);
        }
        Ok(())
    }

    pub fn answer_knock(
        &self,
        code: &str,
        by: PeerId,
        id: PeerId,
        allow: bool,
    ) -> Result<(), ErrorCode> {
        let mut rooms = self.rooms.lock().unwrap();
        let room = rooms.get_mut(code).ok_or(ErrorCode::NotFound)?;
        if room.host != by {
            return Err(ErrorCode::BadRequest);
        }
        if allow {
            return room.admit(code, id);
        }
        let w = room.stop_waiting(id).ok_or(ErrorCode::BadRequest)?;
        w.turn_away(ErrorCode::Refused);
        Ok(())
    }

    // also turns away anyone waiting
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
        if locked {
            room.turn_everyone_away(ErrorCode::LockedRoom);
        }
        Ok(())
    }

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

// constant time so you can't guess digits from how long it takes
fn pins_match(a: &Pin, b: &Pin) -> bool {
    a.0.as_bytes().ct_eq(b.0.as_bytes()).into()
}

fn tickets_match(a: &Ticket, b: &Ticket) -> bool {
    a.0.as_bytes().ct_eq(b.0.as_bytes()).into()
}

fn random_ticket() -> Ticket {
    let bytes: [u8; 16] = rand::rng().random();
    Ticket(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn ice_servers() -> Vec<IceServer> {
    crate::turn::ice_servers()
}

fn random_code() -> String {
    let mut rng = rand::rng();
    (0..CODE_LEN)
        .map(|_| CODE_ALPHABET[rng.random_range(0..CODE_ALPHABET.len())] as char)
        .collect()
}

fn random_pin() -> Pin {
    let n = rand::rng().random_range(0..10_000);
    Pin(format!("{n:04}"))
}

pub fn normalize_code(raw: &str) -> Option<String> {
    let code = raw.trim().to_ascii_uppercase();
    let ok = code.len() == CODE_LEN && code.bytes().all(|b| CODE_ALPHABET.contains(&b));
    ok.then_some(code)
}

pub fn valid_pin(pin: &Pin) -> bool {
    pin.0.len() == 4 && pin.0.bytes().all(|b| b.is_ascii_digit())
}

// A-Z and 0-9 only, max 12. the site does this too but don't trust it
pub fn clean_name(raw: &str) -> Option<String> {
    let name: String = raw
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .take(MAX_NAME_CHARS)
        .collect();
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outbox() -> (Outbox, mpsc::Receiver<ServerMsg>) {
        mpsc::channel(16)
    }

    fn sdp() -> Box<RawValue> {
        RawValue::from_string(r#"{"sdp":"x"}"#.into()).unwrap()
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
        assert_eq!(normalize_code("KXMRO"), None); // has an O
        assert!(!valid_pin(&Pin("482".into())));
        assert!(!valid_pin(&Pin("48a1".into())));
    }

    #[test]
    fn names_are_cleaned() {
        let clean = |raw: &str| clean_name(raw).unwrap_or_default();
        assert_eq!(clean_name(""), None);
        assert_eq!(clean_name("  !? "), None);
        assert_eq!(clean("  ana  "), "ANA");
        assert_eq!(clean("Ad esh_2!"), "ADESH2");
        assert_eq!(clean("A\nn\ta"), "ANA");
        assert_eq!(clean("Zoë"), "ZO");
        assert_eq!(clean(&"x".repeat(50)).chars().count(), 12);
    }

    #[test]
    fn join_tells_existing_members() {
        let state = Rooms::default();
        let (host_box, mut host_inbox) = outbox();
        let (code, pin, _) = state.create_room(1, "Ana".into(), host_box);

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
        let (code, pin, _) = state.create_room(1, "Ana".into(), outbox().0);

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
            state
                .join(&code, &pin, id, format!("P{id}"), outbox().0)
                .unwrap();
        }
        assert_eq!(
            err(state.join(&code, &pin, 9, "B".into(), outbox().0)),
            ErrorCode::Full
        );
    }

    #[test]
    fn taken_names_are_refused() {
        let state = Rooms::default();
        let (code, pin, _) = state.create_room(1, "ANA".into(), outbox().0);
        let join = |id, name: &str| state.join(&code, &pin, id, name.into(), outbox().0);

        assert_eq!(join(2, "ANA").unwrap_err(), ErrorCode::NameTaken);
        assert!(join(2, "BEN").is_ok());
        assert_eq!(join(3, "BEN").unwrap_err(), ErrorCode::NameTaken);

        state.leave(&code, 2);
        assert!(join(3, "BEN").is_ok());
    }

    #[test]
    fn room_is_deleted_when_last_member_leaves() {
        let state = Rooms::default();
        let (code, _pin, _) = state.create_room(1, "Ana".into(), outbox().0);
        assert_eq!(state.room_count(), 1);

        state.leave(&code, 1);
        assert_eq!(state.room_count(), 0);
    }

    #[test]
    fn host_leaving_hands_over_to_oldest() {
        let state = Rooms::default();
        let (code, pin, _) = state.create_room(1, "Ana".into(), outbox().0);
        let (ben_box, mut ben_inbox) = outbox();
        state.join(&code, &pin, 2, "Ben".into(), ben_box).unwrap();
        state
            .join(&code, &pin, 3, "Cat".into(), outbox().0)
            .unwrap();
        while ben_inbox.try_recv().is_ok() {} // skip "Cat joined"

        state.leave(&code, 1);
        assert!(matches!(
            ben_inbox.try_recv(),
            Ok(ServerMsg::PeerLeft { id: 1 })
        ));
        assert!(matches!(
            ben_inbox.try_recv(),
            Ok(ServerMsg::HostChanged { id: 2 })
        ));
        assert!(matches!(
            ben_inbox.try_recv(),
            Ok(ServerMsg::PinReset { pin: p }) if p == pin
        ));
    }

    // ana hosts, ben and cat join
    fn room_of_three(
        state: &Rooms,
    ) -> (
        String,
        Outbox,
        Ticket,
        mpsc::Receiver<ServerMsg>,
        mpsc::Receiver<ServerMsg>,
    ) {
        let (ana_box, _) = outbox();
        let (code, pin, ticket) = state.create_room(1, "Ana".into(), ana_box.clone());
        let (ben_box, mut ben_inbox) = outbox();
        let (cat_box, cat_inbox) = outbox();
        state.join(&code, &pin, 2, "Ben".into(), ben_box).unwrap();
        state.join(&code, &pin, 3, "Cat".into(), cat_box).unwrap();
        while ben_inbox.try_recv().is_ok() {} // skip "Cat joined"
        (code, ana_box, ticket, ben_inbox, cat_inbox)
    }

    #[test]
    fn host_dropping_hands_over_at_once_and_gets_it_back() {
        let state = Rooms::default();
        let (code, ana_box, ana_ticket, mut ben_inbox, mut cat_inbox) = room_of_three(&state);
        let t0 = Instant::now();

        // ana drops, ben should be host
        state.disconnect(&code, 1, &ana_box, t0);
        assert!(matches!(
            ben_inbox.try_recv(),
            Ok(ServerMsg::HostChanged { id: 2 })
        ));
        assert!(matches!(
            ben_inbox.try_recv(),
            Ok(ServerMsg::PinReset { .. })
        ));
        while cat_inbox.try_recv().is_ok() {}
        assert!(state.set_locked(&code, 2, true).is_ok());
        assert!(matches!(
            ben_inbox.try_recv(),
            Ok(ServerMsg::RoomLocked { .. })
        ));
        assert!(matches!(
            cat_inbox.try_recv(),
            Ok(ServerMsg::RoomLocked { .. })
        ));

        // ana comes back, host again
        let (new_box, mut ana_inbox) = outbox();
        let (reply, _) = state.rejoin(&code, &ana_ticket, new_box).unwrap();
        assert!(matches!(reply, ServerMsg::Joined { host_id: 1, .. }));
        assert!(matches!(
            ana_inbox.try_recv(),
            Ok(ServerMsg::PinReset { .. })
        ));
        assert!(matches!(
            ben_inbox.try_recv(),
            Ok(ServerMsg::HostChanged { id: 1 })
        ));
        assert!(matches!(
            cat_inbox.try_recv(),
            Ok(ServerMsg::HostChanged { id: 1 })
        ));
        assert_eq!(
            state.set_locked(&code, 2, false),
            Err(ErrorCode::BadRequest)
        );
    }

    fn join_as(state: &Rooms, code: &str, pin: &Pin, id: PeerId, name: &str) -> (Outbox, Ticket) {
        let (tx, _) = outbox();
        match state.join(code, pin, id, name.into(), tx.clone()).unwrap() {
            ServerMsg::Joined { ticket, .. } => (tx, ticket),
            other => panic!("{other:?}"),
        }
    }

    fn host_after_rejoin(state: &Rooms, code: &str, ticket: &Ticket) -> PeerId {
        match state.rejoin(code, ticket, outbox().0).unwrap().0 {
            ServerMsg::Joined { host_id, .. } => host_id,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn everyone_dropping_keeps_the_host_whatever_order_they_return() {
        for return_order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            for drop_order in [[0, 1, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
                let state = Rooms::default();
                let (ana_box, _) = outbox();
                let (code, pin, ana) = state.create_room(1, "ANA".into(), ana_box.clone());
                let (ben_box, ben) = join_as(&state, &code, &pin, 2, "BEN");
                let (cat_box, cat) = join_as(&state, &code, &pin, 3, "CAT");
                let seats = [(1, ana_box, ana), (2, ben_box, ben), (3, cat_box, cat)];

                for i in drop_order {
                    state.disconnect(&code, seats[i].0, &seats[i].1, Instant::now());
                }
                let mut host = 0;
                for (n, i) in return_order.into_iter().enumerate() {
                    host = host_after_rejoin(&state, &code, &seats[i].2);
                    if n == 0 {
                        assert_eq!(host, seats[i].0, "first one back stands in");
                    }
                }
                assert_eq!(host, 1, "dropped {drop_order:?}, returned {return_order:?}");
            }
        }
    }

    #[test]
    fn host_away_too_long_leaves_the_stand_in_as_host() {
        let state = Rooms::default();
        let (code, ana_box, ana_ticket, _ben_inbox, _cat_inbox) = room_of_three(&state);
        let t0 = Instant::now();
        state.disconnect(&code, 1, &ana_box, t0);
        state.sweep(t0 + REJOIN_GRACE);
        assert!(state.rejoin(&code, &ana_ticket, outbox().0).is_err());
        assert!(state.reset_pin(&code, 2).is_ok());
    }

    #[test]
    fn handover_skips_people_whose_connection_dropped() {
        let state = Rooms::default();
        let (ben_box, _) = outbox();
        let (code, pin, _) = state.create_room(1, "Ana".into(), outbox().0);
        state
            .join(&code, &pin, 2, "Ben".into(), ben_box.clone())
            .unwrap();
        state
            .join(&code, &pin, 3, "Cat".into(), outbox().0)
            .unwrap();

        // ben is away so cat should get it
        state.disconnect(&code, 2, &ben_box, Instant::now());
        state.leave(&code, 1);
        assert!(state.reset_pin(&code, 3).is_ok());
        assert!(state.reset_pin(&code, 2).is_err());
    }

    #[test]
    fn many_wrong_pins_from_anyone_change_the_pin() {
        let state = Rooms::default();
        let (host_box, mut host_inbox) = outbox();
        let (code, pin, _) = state.create_room(1, "Ana".into(), host_box);
        let wrong = Pin(if pin.0 == "0000" { "1111" } else { "0000" }.into());
        let t0 = Instant::now();
        let guess = |t| state.join_at(&code, &wrong, 9, "Eve".into(), outbox().0, t);

        // one below the limit
        for _ in 0..ROOM_WRONG_PINS - 1 {
            assert_eq!(guess(t0).unwrap_err(), ErrorCode::BadPin);
        }
        assert!(host_inbox.try_recv().is_err());

        assert_eq!(guess(t0).unwrap_err(), ErrorCode::BadPin);
        let Ok(ServerMsg::PinReset { pin: new_pin }) = host_inbox.try_recv() else {
            panic!("host should get the new PIN");
        };
        assert_ne!(new_pin, pin);
        let join = |p: &Pin| state.join(&code, p, 2, "Ben".into(), outbox().0);
        assert_eq!(join(&pin).unwrap_err(), ErrorCode::BadPin);
        assert!(join(&new_pin).is_ok());
    }

    #[test]
    fn wrong_pins_are_forgotten_after_the_window() {
        let state = Rooms::default();
        let (host_box, mut host_inbox) = outbox();
        let (code, pin, _) = state.create_room(1, "Ana".into(), host_box);
        let wrong = Pin(if pin.0 == "0000" { "1111" } else { "0000" }.into());
        let t0 = Instant::now();
        let guess = |t| state.join_at(&code, &wrong, 9, "Eve".into(), outbox().0, t);
        for _ in 0..ROOM_WRONG_PINS - 1 {
            let _ = guess(t0);
        }
        // slow typos shouldn't change the pin
        let _ = guess(t0 + ROOM_WRONG_PINS_WINDOW);
        assert!(host_inbox.try_recv().is_err());
    }

    #[test]
    fn a_dropped_seat_doesnt_block_its_own_name() {
        let state = Rooms::default();
        let (host_box, mut host_inbox) = outbox();
        let (ben_box, _) = outbox();
        let (code, pin, _) = state.create_room(1, "ANA".into(), host_box);
        let join = |id, b: Outbox| state.join(&code, &pin, id, "BEN".into(), b);
        join(2, ben_box.clone()).unwrap();
        assert_eq!(join(3, outbox().0).unwrap_err(), ErrorCode::NameTaken);

        // ben comes back through the invite link
        state.disconnect(&code, 2, &ben_box, Instant::now());
        while host_inbox.try_recv().is_ok() {}
        let Ok(ServerMsg::Joined { peers, host_id, .. }) = join(3, outbox().0) else {
            panic!("Ben should get back in");
        };
        assert_eq!((peers.len(), peers[0].id, host_id), (1, 1, 1));
        assert!(matches!(
            host_inbox.try_recv(),
            Ok(ServerMsg::PeerLeft { id: 2 })
        ));
        assert!(matches!(
            host_inbox.try_recv(),
            Ok(ServerMsg::PeerJoined { id: 3, .. })
        ));
    }

    #[test]
    fn coming_back_alone_makes_you_host() {
        let state = Rooms::default();
        let (ana_box, _) = outbox();
        let (code, pin, _) = state.create_room(1, "ANA".into(), ana_box.clone());
        state.disconnect(&code, 1, &ana_box, Instant::now());
        let (new_box, _new_inbox) = outbox();
        let reply = state.join(&code, &pin, 2, "ANA".into(), new_box).unwrap();
        assert!(matches!(reply, ServerMsg::Joined { host_id: 2, .. }));
        assert!(state.reset_pin(&code, 2).is_ok());
    }

    #[test]
    fn a_full_room_still_lets_a_dropped_member_back() {
        let state = Rooms::default();
        let (ana_box, _) = outbox();
        let (code, pin, _) = state.create_room(1, "ANA".into(), ana_box.clone());
        let join = |id, name: &str| state.join(&code, &pin, id, name.into(), outbox().0);
        for id in 2..=MAX_MEMBERS as PeerId {
            join(id, &format!("P{id}")).unwrap();
        }
        state.disconnect(&code, 1, &ana_box, Instant::now());
        assert_eq!(join(20, "NEW").unwrap_err(), ErrorCode::Full);
        assert!(join(21, "ANA").is_ok());
    }

    #[test]
    fn signals_only_reach_the_same_room() {
        let state = Rooms::default();
        let (code, pin, _) = state.create_room(1, "Ana".into(), outbox().0);
        let (ben_box, mut ben_inbox) = outbox();
        state.join(&code, &pin, 2, "Ben".into(), ben_box).unwrap();
        let (other_code, _, _) = state.create_room(3, "Eve".into(), outbox().0);

        state.relay(&code, 1, 2, sdp());
        assert!(matches!(
            ben_inbox.try_recv(),
            Ok(ServerMsg::Signal { from: 1, .. })
        ));

        // eve is in another room
        state.relay(&other_code, 3, 2, sdp());
        state.relay(&code, 3, 2, sdp());
        assert!(ben_inbox.try_recv().is_err());
    }

    #[test]
    fn mute_is_broadcast() {
        let state = Rooms::default();
        let (ana_box, mut ana_inbox) = outbox();
        let (code, pin, _) = state.create_room(1, "Ana".into(), ana_box);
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
        let (code, pin, _) = state.create_room(1, "Ana".into(), outbox().0);
        let (ben_box, mut ben_inbox) = outbox();
        state.join(&code, &pin, 2, "Ben".into(), ben_box).unwrap();

        assert_eq!(state.kick(&code, 2, 1), Err(ErrorCode::BadRequest)); // not host
        let new_pin = state.kick(&code, 1, 2).unwrap();
        assert!(matches!(ben_inbox.try_recv(), Ok(ServerMsg::Kicked)));
        assert_eq!(state.kick(&code, 1, 2), Err(ErrorCode::BadRequest)); // already gone

        assert_ne!(new_pin, pin);
        let rejoin = |p| state.join(&code, p, 3, "Ben".into(), outbox().0);
        assert_eq!(rejoin(&pin).unwrap_err(), ErrorCode::BadPin);
        assert!(rejoin(&new_pin).is_ok());
    }

    #[test]
    fn host_can_mute_others_for_everyone() {
        let state = Rooms::default();
        let (ana_box, mut ana_inbox) = outbox();
        let (code, pin, _) = state.create_room(1, "Ana".into(), ana_box);
        let (ben_box, mut ben_inbox) = outbox();
        state.join(&code, &pin, 2, "Ben".into(), ben_box).unwrap();
        let (cat_box, mut cat_inbox) = outbox();
        state.join(&code, &pin, 3, "Cat".into(), cat_box).unwrap();
        while ana_inbox.try_recv().is_ok() {}
        while ben_inbox.try_recv().is_ok() {}

        // not host, or muting yourself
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
        let (code, pin, _) = state.create_room(1, "Ana".into(), ana_box);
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
        assert_eq!(join(&wrong).unwrap_err(), ErrorCode::BadPin); // pin is checked first

        state.set_locked(&code, 1, false).unwrap();
        assert!(join(&pin).is_ok());
    }

    #[test]
    fn reset_pin_locks_out_old_pin() {
        let state = Rooms::default();
        let (code, old_pin, _) = state.create_room(1, "Ana".into(), outbox().0);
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

    #[test]
    fn dropped_seat_is_kept_for_the_grace_period() {
        let state = Rooms::default();
        let (ana_box, _ana_inbox) = outbox();
        let (code, _pin, ticket) = state.create_room(1, "Ana".into(), ana_box.clone());
        let t0 = Instant::now();

        state.disconnect(&code, 1, &ana_box, t0);
        state.sweep(t0 + REJOIN_GRACE / 2);
        assert_eq!(state.room_count(), 1);

        let (new_box, mut new_inbox) = outbox();
        let (reply, id) = state.rejoin(&code, &ticket, new_box).unwrap();
        assert_eq!(id, 1);
        assert!(matches!(reply, ServerMsg::Joined { host_id: 1, .. }));
        assert!(matches!(
            new_inbox.try_recv(),
            Ok(ServerMsg::PinReset { .. })
        ));

        state.sweep(t0 + REJOIN_GRACE * 2);
        assert_eq!(state.room_count(), 1);
    }

    #[test]
    fn seat_is_freed_after_the_grace_period() {
        let state = Rooms::default();
        let (ana_box, _ana_inbox) = outbox();
        let (code, pin, _) = state.create_room(1, "Ana".into(), ana_box.clone());
        let (ben_box, _ben_inbox) = outbox();
        let ben_joined = state.join(&code, &pin, 2, "Ben".into(), ben_box.clone());
        let Ok(ServerMsg::Joined {
            ticket: ben_ticket, ..
        }) = ben_joined
        else {
            panic!("Ben should get in");
        };
        let t0 = Instant::now();

        state.disconnect(&code, 2, &ben_box, t0);
        state.sweep(t0 + REJOIN_GRACE);
        assert!(state.rejoin(&code, &ben_ticket, outbox().0).is_err());
        assert!(state.join(&code, &pin, 3, "Ben".into(), outbox().0).is_ok());

        // wrong connection, ignore
        state.disconnect(&code, 1, &outbox().0, t0);
        state.sweep(t0 + REJOIN_GRACE * 2);
        assert_eq!(state.room_count(), 1);

        state.disconnect(&code, 1, &ana_box, t0);
        state.leave(&code, 3);
        state.sweep(t0 + REJOIN_GRACE * 2);
        assert_eq!(state.room_count(), 0);
    }

    #[test]
    fn rejoin_moves_the_seat_and_tells_the_old_connection() {
        let state = Rooms::default();
        let (old_box, mut old_inbox) = outbox();
        let (code, _pin, ticket) = state.create_room(1, "Ana".into(), old_box.clone());

        // rejoin from another tab while the first is open
        let (new_box, _new_inbox) = outbox();
        state.rejoin(&code, &ticket, new_box).unwrap();
        assert!(matches!(old_inbox.try_recv(), Ok(ServerMsg::Replaced)));

        // old tab closing shouldn't affect the new one
        let t0 = Instant::now();
        state.disconnect(&code, 1, &old_box, t0);
        state.sweep(t0 + REJOIN_GRACE * 2);
        assert_eq!(state.room_count(), 1);
    }

    #[test]
    fn rejoin_needs_the_right_ticket() {
        let state = Rooms::default();
        let (code, _pin, _ticket) = state.create_room(1, "Ana".into(), outbox().0);
        let wrong = Ticket("0".repeat(32));
        assert_eq!(
            state.rejoin(&code, &wrong, outbox().0).err(),
            Some(ErrorCode::NotFound)
        );
        assert_ne!(random_ticket(), random_ticket());
        assert_eq!(random_ticket().0.len(), 32);
    }

    fn asking_room(state: &Rooms) -> (String, Pin, mpsc::Receiver<ServerMsg>) {
        let (host_box, host_inbox) = outbox();
        let (code, pin, _) = state.create_room_asking(1, "ANA".into(), host_box, true);
        (code, pin, host_inbox)
    }

    // turn the messages into short strings
    fn drain(inbox: &mut mpsc::Receiver<ServerMsg>) -> Vec<String> {
        std::iter::from_fn(|| inbox.try_recv().ok())
            .map(|m| match m {
                ServerMsg::Joined { peers, .. } => format!("joined {}", peers.len()),
                ServerMsg::Knock { id, name } => format!("knock {id} {name}"),
                ServerMsg::KnockGone { id } => format!("gone {id}"),
                ServerMsg::PeerJoined { id, .. } => format!("in {id}"),
                ServerMsg::Error { error } => format!("{error:?}"),
                _ => "other".into(),
            })
            .collect()
    }

    #[test]
    fn asking_host_lets_people_in_or_not() {
        let state = Rooms::default();
        let (code, pin, mut host) = asking_room(&state);
        let (ben_box, mut ben) = outbox();
        let (cat_box, mut cat) = outbox();

        let wrong = Pin(if pin.0 == "0000" { "1111" } else { "0000" }.into());
        let bad = state.join(&code, &wrong, 9, "EVE".into(), outbox().0);
        assert_eq!(bad.unwrap_err(), ErrorCode::BadPin);
        assert!(drain(&mut host).is_empty());

        for (id, name, b) in [(2, "BEN", ben_box), (3, "CAT", cat_box)] {
            let reply = state.join(&code, &pin, id, name.into(), b).unwrap();
            assert!(matches!(reply, ServerMsg::Waiting));
        }
        assert_eq!(drain(&mut host), ["knock 2 BEN", "knock 3 CAT"]);

        assert!(state.answer_knock(&code, 2, 2, true).is_err());
        state.relay(&code, 2, 1, sdp());
        assert!(drain(&mut host).is_empty());

        state.answer_knock(&code, 1, 2, true).unwrap();
        state.answer_knock(&code, 1, 3, false).unwrap();
        assert_eq!(drain(&mut host), ["in 2", "gone 2", "gone 3"]);
        assert_eq!(drain(&mut ben), ["joined 1"]);
        assert_eq!(drain(&mut cat), ["Refused"]);
        assert!(state.answer_knock(&code, 1, 3, true).is_err()); // too late
    }

    #[test]
    fn requests_follow_the_host_role() {
        let state = Rooms::default();
        let (host_box, _host) = outbox();
        let (code, pin, ticket) = state.create_room(1, "ANA".into(), host_box.clone());
        let (ben_box, mut ben) = outbox();
        state.join(&code, &pin, 2, "BEN".into(), ben_box).unwrap();
        state.set_ask(&code, 1, true).unwrap();
        state
            .join(&code, &pin, 3, "CAT".into(), outbox().0)
            .unwrap();

        // stand-in host should see who's waiting
        drain(&mut ben);
        state.disconnect(&code, 1, &host_box, Instant::now());
        assert!(drain(&mut ben).contains(&"knock 3 CAT".to_string()));
        // and the real host when they're back
        let (new_box, mut host) = outbox();
        state.rejoin(&code, &ticket, new_box).unwrap();
        assert!(drain(&mut host).contains(&"knock 3 CAT".to_string()));
    }

    #[test]
    fn waiting_ends_when_it_should() {
        let state = Rooms::default();
        let now = Instant::now();
        let wait = |code: &str, pin: &Pin, id, name: &str| {
            let (b, inbox) = outbox();
            state
                .join_at(code, pin, id, name.into(), b.clone(), now)
                .unwrap();
            (b, inbox)
        };

        // they give up
        let (code, pin, mut host) = asking_room(&state);
        let (b, _inbox) = wait(&code, &pin, 2, "BEN");
        state.disconnect(&code, 2, &b, now);
        assert_eq!(drain(&mut host), ["knock 2 BEN", "gone 2"]);

        // nobody answers
        let (_b, mut inbox) = wait(&code, &pin, 3, "CAT");
        state.sweep(now + WAIT_LIMIT);
        assert_eq!(drain(&mut inbox), ["NoAnswer"]);

        let (_b, mut inbox) = wait(&code, &pin, 4, "DAN");
        state.set_locked(&code, 1, true).unwrap();
        assert_eq!(drain(&mut inbox), ["LockedRoom"]);
        state.set_locked(&code, 1, false).unwrap();
        let (_b, mut inbox) = wait(&code, &pin, 5, "EVE");
        state.set_ask(&code, 1, false).unwrap();
        assert_eq!(drain(&mut inbox), ["joined 1"]);
        state.leave(&code, 5);
        state.set_ask(&code, 1, true).unwrap();
        let (_b, mut inbox) = wait(&code, &pin, 6, "FAY");
        state.leave(&code, 1);
        assert_eq!(drain(&mut inbox), ["NotFound"]);
        assert_eq!(state.room_count(), 0);
    }

    #[test]
    fn waiting_list_is_limited_and_a_full_room_keeps_people_waiting() {
        let state = Rooms::default();
        let (code, pin, _host) = asking_room(&state);
        let mut boxes = Vec::new();
        for id in 2..10 {
            let (b, inbox) = outbox();
            boxes.push(inbox);
            state.join(&code, &pin, id, format!("P{id}"), b).unwrap();
        }
        let same = state.join(&code, &pin, 20, "P2".into(), outbox().0);
        assert_eq!(same.unwrap_err(), ErrorCode::NameTaken);
        let ninth = state.join(&code, &pin, 21, "LATE".into(), outbox().0);
        assert_eq!(ninth.unwrap_err(), ErrorCode::RateLimited);

        for id in 2..9 {
            state.answer_knock(&code, 1, id, true).unwrap();
        }
        assert_eq!(state.answer_knock(&code, 1, 9, true), Err(ErrorCode::Full));
        state.leave(&code, 2);
        state.answer_knock(&code, 1, 9, true).unwrap();
        assert_eq!(drain(&mut boxes[7]), ["joined 7"]);
    }
}
