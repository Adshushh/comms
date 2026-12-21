//! Where rooms live: a dictionary in memory, `code -> Room`.
//!
//! Every connected client runs as its own task, and they all share this one
//! dictionary. A `Mutex` ("mutual exclusion") makes sure only one task touches
//! it at a time. Like Python's `threading.Lock`: you `lock()` it, use the data,
//! and it unlocks automatically at the end of the block.

use crate::protocol::{PeerId, Pin};
use rand::Rng;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// 24 letters: A-Z without I and O (they look like 1 and 0).
const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
const CODE_LEN: usize = 5;
const MAX_NAME_CHARS: usize = 24;

pub struct Member {
    pub id: PeerId,
    pub name: String,
    pub muted: bool,
}

pub struct Room {
    pub pin: Pin,
    pub host: PeerId,
    /// Oldest first, so the next host is simply `members[0]`.
    pub members: Vec<Member>,
}

/// Everything the server remembers. One copy, shared by all connections.
#[derive(Default)]
pub struct AppState {
    rooms: Mutex<HashMap<String, Room>>,
    /// Counter for handing out peer ids. "Atomic" means many tasks can
    /// increment it at once without a lock and still never get the same number.
    next_id: AtomicU64,
}

impl AppState {
    /// A fresh id for a new connection: 1, 2, 3, ...
    pub fn new_peer_id(&self) -> PeerId {
        self.next_id.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Make a new room with `id` as its host and only member.
    /// Returns the room's code and PIN.
    pub fn create_room(&self, id: PeerId, name: String) -> (String, Pin) {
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
            members: vec![Member { id, name, muted: false }],
        };
        rooms.insert(code.clone(), room);
        (code, pin)
    }

    /// Remove `id` from room `code`. Deletes the room if it's now empty,
    /// which frees its code for reuse.
    pub fn leave(&self, code: &str, id: PeerId) {
        let mut rooms = self.rooms.lock().unwrap();
        // `let ... else` = "if the room doesn't exist, just return".
        let Some(room) = rooms.get_mut(code) else {
            return;
        };
        room.members.retain(|m| m.id != id); // keep everyone except `id`
        if room.members.is_empty() {
            rooms.remove(code);
        }
    }

    #[cfg(test)]
    fn room_count(&self) -> usize {
        self.rooms.lock().unwrap().len()
    }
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

/// Tidy a user-supplied name: drop invisible control characters, trim
/// spaces, cap at 24 characters, and use "Guest" if nothing is left.
pub fn clean_name(raw: &str) -> String {
    let name: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME_CHARS)
        .collect();
    let name = name.trim();
    if name.is_empty() {
        "Guest".to_string()
    } else {
        name.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            let Pin(pin) = random_pin();
            assert_eq!(pin.len(), 4);
            assert!(pin.chars().all(|c| c.is_ascii_digit()), "{pin}");
        }
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name(""), "Guest");
        assert_eq!(clean_name("   "), "Guest");
        assert_eq!(clean_name("  Ana  "), "Ana");
        assert_eq!(clean_name("A\nn\ta"), "Ana");
        assert_eq!(clean_name(&"x".repeat(50)).chars().count(), 24);
    }

    #[test]
    fn room_is_deleted_when_last_member_leaves() {
        let state = AppState::default();
        let id = state.new_peer_id();
        let (code, _pin) = state.create_room(id, "Ana".into());
        assert_eq!(state.room_count(), 1);

        state.leave(&code, id);
        assert_eq!(state.room_count(), 0);
    }

    #[test]
    fn peer_ids_are_unique() {
        let state = AppState::default();
        assert_ne!(state.new_peer_id(), state.new_peer_id());
    }
}
