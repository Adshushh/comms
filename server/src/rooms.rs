//! Where rooms live: a dictionary in memory, `code -> Room`, plus the rules
//! for joining and leaving.
//!
//! Every connected client runs as its own task, and they all share this one
//! dictionary. A `Mutex` ("mutual exclusion") makes sure only one task touches
//! it at a time. Like Python's `threading.Lock`: you `lock()` it, use the data,
//! and it unlocks automatically at the end of the function.

use crate::protocol::{ErrorCode, IceServer, PeerId, PeerInfo, Pin, ServerMsg, Ticket};
use rand::Rng;
use serde_json::value::RawValue;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;
use tokio::sync::mpsc;

/// 24 letters: A-Z without I and O (they look like 1 and 0).
const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
const CODE_LEN: usize = 5;
const MAX_NAME_CHARS: usize = 12;
/// Mesh limit: everyone connects to everyone, so keep rooms small.
pub const MAX_MEMBERS: usize = 8;
/// After a dropped connection (not LEAVE), your seat is kept this long so
/// you can rejoin with your ticket. Long enough for a Wi-Fi blip, a reload,
/// or a background tab that Chrome only wakes about once a minute.
pub const REJOIN_GRACE: Duration = Duration::from_secs(60);
/// Wrong PINs a room takes, from everyone together, before its PIN is
/// changed. The per-IP lockout (security.rs) stops one person; this stops
/// many IPs at once (a botnet) from sharing out the 10,000 PINs.
const ROOM_WRONG_PINS: u32 = 30;
const ROOM_WRONG_PINS_WINDOW: Duration = Duration::from_secs(10 * 60);

/// How many people can wait to be let in, and for how long.
const MAX_WAITING: usize = 8;
pub const WAIT_LIMIT: Duration = Duration::from_secs(3 * 60);

/// The sending end of a connection's "outbox": a queue of messages waiting to
/// be written to that person's WebSocket. Anyone holding it can drop a message
/// in; the connection's own task takes them out and sends them.
pub type Outbox = mpsc::Sender<ServerMsg>;

pub struct Member {
    pub id: PeerId,
    pub name: String,
    pub muted: bool,
    outbox: Outbox,
    /// Shown to `rejoin` to get this seat back.
    ticket: Ticket,
    /// When their connection dropped, if it has. Cleared on rejoin; after
    /// REJOIN_GRACE they're removed for good.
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

    /// Queue a message for this member. `try_send` never waits: if their
    /// outbox is full (a stuck client), the message is dropped. The heartbeat
    /// will disconnect a truly dead client soon anyway.
    fn send(&self, msg: ServerMsg) {
        let _ = self.outbox.try_send(msg);
    }
}

/// Someone with the right PIN, waiting for the host to let them in. Not a
/// member: they can't see or reach anyone in the room.
struct Waiting {
    id: PeerId,
    name: String,
    outbox: Outbox,
    since: Instant,
}

impl Waiting {
    /// Tell them they're not coming in.
    fn turn_away(&self, error: ErrorCode) {
        let _ = self.outbox.try_send(ServerMsg::Error { error });
    }
}

pub struct Room {
    pin: Pin,
    host: PeerId,
    /// Oldest first, so the next host is simply `members[0]`.
    members: Vec<Member>,
    /// Set by the host: while true, nobody new can join.
    locked: bool,
    /// Set by the host: while true, newcomers wait until the host lets them in.
    ask: bool,
    /// Who's waiting, longest first.
    waiting: Vec<Waiting>,
    /// The host whose connection dropped. Someone else stands in as host
    /// meanwhile; if this person rejoins within REJOIN_GRACE, they get the
    /// host role back. If the stand-in drops too, this stays the first one.
    returning_host: Option<PeerId>,
    /// Wrong PINs tried on this room since `wrong_pins_since`.
    wrong_pins: u32,
    wrong_pins_since: Instant,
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
        if self.returning_host == Some(id) {
            self.returning_host = None; // gone for good: no comeback
        }
        if self.host == id {
            // Prefer someone who's actually connected; if nobody is, the
            // oldest away seat (they may still rejoin).
            let next = self
                .oldest_connected(id)
                .or_else(|| self.members.first().map(|m| m.id));
            if let Some(next) = next {
                self.make_host(next);
            }
        }
        true
    }

    /// The longest-standing member other than `except` whose connection is up.
    fn oldest_connected(&self, except: PeerId) -> Option<PeerId> {
        self.members
            .iter()
            .find(|m| m.id != except && m.away_since.is_none())
            .map(|m| m.id)
    }

    /// Give the host role to `id`: tell everyone, and tell the new host the
    /// PIN (they need it to invite people or reset it).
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

    /// Tell the host about everyone waiting: for a host who's new, or back.
    fn show_waiting(&self) {
        for w in &self.waiting {
            self.send_host(ServerMsg::Knock {
                id: w.id,
                name: w.name.clone(),
            });
        }
    }

    /// Take `id` off the waiting list (and off the host's screen).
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

    /// Can someone called `name` come in? If so, also says whose seat they
    /// take over, if any.
    ///
    /// Usernames are unique within a room. If the name belongs to someone
    /// whose connection dropped, it's most likely them, back through the
    /// invite link without their ticket: the newcomer replaces that seat
    /// instead of waiting for it to expire. They're a new member, though:
    /// without the ticket we can't be sure who it is, so a host role held by
    /// a stand-in doesn't come back.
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

    /// Give someone a seat, tell everyone else, and return the `joined`
    /// message for them.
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
        // The old seat goes only now that the newcomer is in, so that if
        // nobody else is connected, the host role passes to them.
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

    /// Let someone who's waiting in. If the room is full they keep waiting.
    fn admit(&mut self, code: &str, id: PeerId) -> Result<(), ErrorCode> {
        let w = self.waiting.iter().find(|w| w.id == id);
        let w = w.ok_or(ErrorCode::BadRequest)?; // gave up a moment ago
        let (name, outbox) = (w.name.clone(), w.outbox.clone());
        match self.seat(code, id, name, outbox.clone()) {
            Ok(joined) => {
                self.stop_waiting(id);
                // Before anything else can reach them: we hold the lock.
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

    /// Count a wrong PIN. Too many from everyone together: the room gets a
    /// new PIN (sent to the host), so the guessing starts over from nothing.
    /// People already inside aren't affected; only new joiners need the PIN.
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
    /// Returns the room's code, PIN and the creator's rejoin ticket.
    #[cfg(test)] // the server itself uses create_room_asking
    pub fn create_room(&self, id: PeerId, name: String, outbox: Outbox) -> (String, Pin, Ticket) {
        self.create_room_asking(id, name, outbox, false)
    }

    /// `create_room`, choosing whether newcomers have to be let in.
    pub fn create_room_asking(
        &self,
        id: PeerId,
        name: String,
        outbox: Outbox,
        ask: bool,
    ) -> (String, Pin, Ticket) {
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

    /// Add `id` to room `code` if the PIN is right and there's space.
    /// Tells everyone already inside, and returns the `joined` reply for the
    /// newcomer (with the list of people already there). If the host wants to
    /// be asked first, they're put on the waiting list and the reply is
    /// `waiting`.
    ///
    /// `Result<T, E>` is either `Ok(T)` (it worked) or `Err(E)` (why not).
    #[cfg(test)] // the server itself uses join_at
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

    /// `join`, with the time passed in (so tests can move the clock).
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

        // `?` means: if this is an error, return it right now.
        let room = rooms.get_mut(code).ok_or(ErrorCode::NotFound)?;
        if !pins_match(&room.pin, pin) {
            room.wrong_pin(now);
            return Err(ErrorCode::BadPin);
        }
        // Checked after the PIN, so only people who know it learn it's locked.
        if room.locked {
            return Err(ErrorCode::LockedRoom);
        }
        if !room.ask {
            return room.seat(code, id, name, outbox);
        }
        // The host has to let them in. Say now if it can't work anyway (after
        // the PIN, so only people who know it can find out who's inside).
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

    /// Take a seat back with its ticket: after a dropped connection, or to
    /// move it to another tab. Skips the PIN and the lock (you're already a
    /// member). Whatever connection held the seat before is told `replaced`.
    /// Returns the `joined` reply and your id (the seat's id, kept).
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

        // If the old connection is still open (another tab), tell it it's out.
        // If it's already gone, this just goes nowhere.
        member.send(ServerMsg::Replaced);
        member.outbox = outbox;
        member.away_since = None;
        let (id, muted) = (member.id, member.muted);
        let host_away = room
            .members
            .iter()
            .any(|m| m.id == room.host && m.away_since.is_some());
        if room.returning_host == Some(id) {
            // The host came back in time: the role goes back to them.
            room.returning_host = None;
            room.host = id;
            room.broadcast(id, &ServerMsg::HostChanged { id });
        } else if host_away {
            // Everyone had dropped, and we're back before the host: stand in.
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
            // Queued after the `joined` reply: the host needs today's PIN.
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

    /// A connection dropped without saying LEAVE. Keep the seat for
    /// REJOIN_GRACE in case they come back. `outbox` identifies the
    /// connection: if the seat has already moved to a newer connection
    /// (they rejoined first), this old one dropping changes nothing.
    pub fn disconnect(&self, code: &str, id: PeerId, outbox: &Outbox, now: Instant) {
        let mut rooms = self.rooms.lock().unwrap();
        let Some(room) = rooms.get_mut(code) else {
            return;
        };
        room.stop_waiting(id); // nothing to keep for someone not in yet
        if let Some(m) = room.members.iter_mut().find(|m| m.id == id)
            && m.outbox.same_channel(outbox)
        {
            m.away_since = Some(now);
            // The host dropped: the oldest connected member stands in right
            // away (so someone can still kick or lock), and the host gets the
            // role back if they rejoin in time.
            if room.host == id
                && let Some(next) = room.oldest_connected(id)
            {
                // Only if nobody has a claim yet: when a stand-in drops too,
                // the role still belongs to the host they stood in for.
                room.returning_host.get_or_insert(id);
                room.make_host(next);
            }
        }
    }

    /// Remove everyone who's been away longer than REJOIN_GRACE (telling the
    /// others, handing over host), and delete rooms left empty. Run every
    /// few seconds.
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

    /// Remove `id` from room `code`, or from its waiting list. Deletes the room if it's now empty,
    /// which frees its code for reuse.
    pub fn leave(&self, code: &str, id: PeerId) {
        let mut rooms = self.rooms.lock().unwrap();
        // `let ... else` = "if the room doesn't exist, just return".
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

    /// Pass a WebRTC setup message from `from` to `to`. Only works if both
    /// are in room `code`, so you can't message strangers in other rooms.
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

    /// Host only: turn "ask to join" on or off, and tell everyone in the room.
    /// Turning it off lets in whoever is waiting: they have the PIN, and
    /// that's all anyone needs now.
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
            // Whoever is left didn't fit.
            room.turn_everyone_away(ErrorCode::Full);
        }
        Ok(())
    }

    /// Host only: let someone who's waiting in, or turn them away.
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

    /// Host only: lock or unlock the room, and tell everyone in it. Locking
    /// also turns away whoever is waiting to be let in.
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

/// Constant-time, like PINs.
fn tickets_match(a: &Ticket, b: &Ticket) -> bool {
    a.0.as_bytes().ct_eq(b.0.as_bytes()).into()
}

/// 128 random bits as 32 hex characters: impossible to guess.
fn random_ticket() -> Ticket {
    let bytes: [u8; 16] = rand::rng().random();
    Ticket(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Servers the browser uses to find a network path to other peers: our own
/// coturn (STUN + TURN with a short-lived login) when configured, else a
/// public STUN server. See `turn.rs`.
pub fn ice_servers() -> Vec<IceServer> {
    crate::turn::ice_servers()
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
/// uppercased (so "ad esh!" becomes "ADESH"), cap at 12 characters. `None` if
/// nothing is left: a username is required. The website does the same as you
/// type; this is the check that can't be skipped.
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

    /// A fake outbox for tests: returns the sender and the receiving end,
    /// so a test can check what a member was sent.
    fn outbox() -> (Outbox, mpsc::Receiver<ServerMsg>) {
        mpsc::channel(16)
    }

    /// Some setup data to relay.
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
        assert_eq!(normalize_code("KXMRO"), None); // O isn't allowed
        assert!(!valid_pin(&Pin("482".into())));
        assert!(!valid_pin(&Pin("48a1".into())));
    }

    #[test]
    fn names_are_cleaned() {
        let clean = |raw: &str| clean_name(raw).unwrap_or_default();
        assert_eq!(clean_name(""), None); // a username is required
        assert_eq!(clean_name("  !? "), None); // nothing usable left
        assert_eq!(clean("  ana  "), "ANA");
        assert_eq!(clean("Ad esh_2!"), "ADESH2");
        assert_eq!(clean("A\nn\ta"), "ANA");
        assert_eq!(clean("Zoë"), "ZO"); // non-English letters are dropped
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

        // Once Ben leaves, his name is free again.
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

    /// Ana (1) hosts, Ben (2) and Cat (3) join. Returns the code, Ana's
    /// outbox and ticket, and Ben's and Cat's inboxes.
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

        // Ana's connection drops: Ben (oldest still here) is host right away.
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
        // Ben can act as host now.
        assert!(state.set_locked(&code, 2, true).is_ok());
        assert!(matches!(
            ben_inbox.try_recv(),
            Ok(ServerMsg::RoomLocked { .. })
        ));
        assert!(matches!(
            cat_inbox.try_recv(),
            Ok(ServerMsg::RoomLocked { .. })
        ));

        // Ana rejoins within the grace period: she's host again.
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

    /// Join as `id`; returns the outbox (to drop the connection) and ticket.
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
        assert!(state.reset_pin(&code, 2).is_ok()); // Ben is host for good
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

        // Ben (the oldest) is away when the host leaves: Cat gets it.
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

        // 29 wrong guesses (from any number of IPs): nothing changes yet.
        for _ in 0..ROOM_WRONG_PINS - 1 {
            assert_eq!(guess(t0).unwrap_err(), ErrorCode::BadPin);
        }
        assert!(host_inbox.try_recv().is_err());

        // The 30th: the room gets a new PIN, and the host is told it.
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
        // A slow trickle (one typo now and then) never changes the PIN.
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
        assert_eq!(
            join(3, outbox().0).unwrap_err(),
            ErrorCode::NameTaken // Ben is connected: his name is his
        );

        // Ben drops and comes back through the invite link.
        state.disconnect(&code, 2, &ben_box, Instant::now());
        while host_inbox.try_recv().is_ok() {}
        let Ok(ServerMsg::Joined { peers, host_id, .. }) = join(3, outbox().0) else {
            panic!("Ben should get back in");
        };
        assert_eq!((peers.len(), peers[0].id, host_id), (1, 1, 1));
        // The others see the old Ben go, then the new one arrive.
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

        // Eve is in another room: her message must not reach Ben.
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
        let (code, pin, _) = state.create_room(1, "Ana".into(), ana_box);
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
        assert_eq!(join(&wrong).unwrap_err(), ErrorCode::BadPin); // PIN still checked first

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

        // Her connection drops: the room (and her seat) survive for now.
        state.disconnect(&code, 1, &ana_box, t0);
        state.sweep(t0 + REJOIN_GRACE / 2);
        assert_eq!(state.room_count(), 1);

        // She comes back on a new connection with her ticket: same seat.
        let (new_box, mut new_inbox) = outbox();
        let (reply, id) = state.rejoin(&code, &ticket, new_box).unwrap();
        assert_eq!(id, 1);
        assert!(matches!(reply, ServerMsg::Joined { host_id: 1, .. }));
        // She's the host, so she's told the PIN again.
        assert!(matches!(
            new_inbox.try_recv(),
            Ok(ServerMsg::PinReset { .. })
        ));

        // Back for good: a later sweep doesn't remove her.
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

        // Ben drops and doesn't come back in time: he's removed for good.
        state.disconnect(&code, 2, &ben_box, t0);
        state.sweep(t0 + REJOIN_GRACE);
        assert!(state.rejoin(&code, &ben_ticket, outbox().0).is_err());
        // ...and his name is free again.
        assert!(state.join(&code, &pin, 3, "Ben".into(), outbox().0).is_ok());

        // A drop reported by the wrong connection is ignored.
        state.disconnect(&code, 1, &outbox().0, t0);
        state.sweep(t0 + REJOIN_GRACE * 2);
        assert_eq!(state.room_count(), 1);

        // Once everyone's been away too long, the room is deleted.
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

        // Another tab rejoins with her ticket while the first is still open.
        let (new_box, _new_inbox) = outbox();
        state.rejoin(&code, &ticket, new_box).unwrap();
        assert!(matches!(old_inbox.try_recv(), Ok(ServerMsg::Replaced)));

        // The old tab closing afterwards must not mark the moved seat away.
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

    /// A room that asks, with its host's inbox.
    fn asking_room(state: &Rooms) -> (String, Pin, mpsc::Receiver<ServerMsg>) {
        let (host_box, host_inbox) = outbox();
        let (code, pin, _) = state.create_room_asking(1, "ANA".into(), host_box, true);
        (code, pin, host_inbox)
    }

    /// Everything waiting in an inbox, in short.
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

        // A wrong PIN never bothers the host.
        let wrong = Pin(if pin.0 == "0000" { "1111" } else { "0000" }.into());
        let bad = state.join(&code, &wrong, 9, "EVE".into(), outbox().0);
        assert_eq!(bad.unwrap_err(), ErrorCode::BadPin);
        assert!(drain(&mut host).is_empty());

        for (id, name, b) in [(2, "BEN", ben_box), (3, "CAT", cat_box)] {
            let reply = state.join(&code, &pin, id, name.into(), b).unwrap();
            assert!(matches!(reply, ServerMsg::Waiting));
        }
        assert_eq!(drain(&mut host), ["knock 2 BEN", "knock 3 CAT"]);

        // Only the host can answer; waiting people can't reach anyone.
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

        // The host drops: the stand-in sees who's waiting...
        drain(&mut ben);
        state.disconnect(&code, 1, &host_box, Instant::now());
        assert!(drain(&mut ben).contains(&"knock 3 CAT".to_string()));
        // ...and so does the host once they're back.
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

        // They give up: the host's list forgets them.
        let (code, pin, mut host) = asking_room(&state);
        let (b, _inbox) = wait(&code, &pin, 2, "BEN");
        state.disconnect(&code, 2, &b, now);
        assert_eq!(drain(&mut host), ["knock 2 BEN", "gone 2"]);

        // Nobody answers.
        let (_b, mut inbox) = wait(&code, &pin, 3, "CAT");
        state.sweep(now + WAIT_LIMIT);
        assert_eq!(drain(&mut inbox), ["NoAnswer"]);

        // Locked, switched to open, and the last person leaving.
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
