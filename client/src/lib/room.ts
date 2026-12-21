import type { PeerId, PeerInfo, ServerMsg } from './protocol'

/** Everything the page knows about the room it's in. */
export type Room = {
  code: string
  myId: PeerId
  hostId: PeerId
  /** Only the host knows the PIN (from `created` or `pin-reset`). */
  pin: string | null
  /** Everyone else in the room, oldest first. */
  peers: PeerInfo[]
  /** Whether I'm muted (by me, or by the host). */
  myMuted: boolean
  /** Whether the host has locked the room to newcomers. */
  locked: boolean
}

/**
 * Work out the room after a server message: takes the old room, returns a
 * new one. It never edits the old object; React spots changes by seeing a
 * new object, so we always build a fresh one (`{ ...room, x }` = copy with x changed).
 */
export function updateRoom(room: Room, msg: ServerMsg): Room {
  switch (msg.type) {
    case 'peer-joined':
      return { ...room, peers: [...room.peers, { id: msg.id, name: msg.name, muted: false }] }
    case 'peer-left':
      return { ...room, peers: room.peers.filter((p) => p.id !== msg.id) }
    case 'peer-muted':
      return {
        ...room,
        peers: room.peers.map((p) => (p.id === msg.id ? { ...p, muted: msg.muted } : p)),
      }
    case 'host-changed':
      return { ...room, hostId: msg.id }
    case 'pin-reset':
      return { ...room, pin: msg.pin }
    case 'force-muted':
      return { ...room, myMuted: true }
    case 'room-locked':
      return { ...room, locked: msg.locked }
    default:
      return room // messages that don't change the room
  }
}
