import type { PeerId, PeerInfo, ServerMsg } from './protocol'

export type Room = {
  code: string
  myId: PeerId
  hostId: PeerId
  // only the host has it
  pin: string | null
  // oldest first
  peers: PeerInfo[]
  myMuted: boolean
  locked: boolean
  ask: boolean
  // people waiting, host only
  knocks: { id: PeerId; name: string }[]
}

// returns a new object so react notices the change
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
      // server sends the list to the new host
      return { ...room, hostId: msg.id, knocks: [] }
    case 'pin-reset':
      return { ...room, pin: msg.pin }
    case 'force-muted':
      return { ...room, myMuted: true }
    case 'room-locked':
      return { ...room, locked: msg.locked }
    case 'room-ask':
      return { ...room, ask: msg.ask }
    case 'knock':
      return { ...room, knocks: [...room.knocks, { id: msg.id, name: msg.name }] }
    case 'knock-gone':
      return { ...room, knocks: room.knocks.filter((k) => k.id !== msg.id) }
    default:
      return room
  }
}
