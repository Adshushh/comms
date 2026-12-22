// The JSON messages exchanged with the signaling server.
// Mirrors server/src/protocol.rs: if you change one, change the other.

export type PeerId = number

export type PeerInfo = { id: PeerId; name: string; muted: boolean }

export type IceServer = { urls: string[]; username?: string; credential?: string }

export type ErrorCode =
  | 'NOT_FOUND'
  | 'BAD_PIN'
  | 'REFUSED'
  | 'NO_ANSWER'
  | 'LOCKED'
  | 'LOCKED_ROOM'
  | 'NAME_TAKEN'
  | 'FULL'
  | 'RATE_LIMITED'
  | 'BAD_REQUEST'

/** Browser → server. */
export type ClientMsg =
  | { type: 'create'; name: string; ask: boolean }
  | { type: 'join'; code: string; pin: string; name: string }
  | { type: 'signal'; to: PeerId; data: unknown }
  | { type: 'mute'; muted: boolean }
  | { type: 'kick'; id: PeerId } // host only; also makes a new PIN
  | { type: 'force-mute'; id: PeerId } // host only
  | { type: 'reset-pin' }
  | { type: 'lock'; locked: boolean } // host only
  | { type: 'set-ask'; ask: boolean } // host only: newcomers must be let in
  | { type: 'answer-knock'; id: PeerId; allow: boolean } // host only
  // Take your seat back after a dropped connection (or move it to this tab).
  | { type: 'rejoin'; code: string; ticket: string }
  | { type: 'leave' }

/** Server → browser. The `type` field tells TypeScript which shape it is. */
export type ServerMsg =
  | {
      type: 'created'
      code: string
      pin: string
      id: PeerId
      iceServers: IceServer[]
      /** Secret for `rejoin`. Like a coat-check ticket: keep it, don't show it. */
      ticket: string
    }
  | {
      type: 'joined' // reply to `join` and to `rejoin`
      code: string
      id: PeerId
      hostId: PeerId
      peers: PeerInfo[]
      iceServers: IceServer[]
      ticket: string
      /** Your own mute state (kept across a rejoin). */
      muted: boolean
      locked: boolean
      ask: boolean
    }
  | { type: 'waiting' } // reply to `join`: the host has to let you in first
  | { type: 'knock'; id: PeerId; name: string } // to the host: someone's asking to join
  | { type: 'knock-gone'; id: PeerId } // ...and is no longer waiting
  | { type: 'error'; error: ErrorCode }
  | { type: 'peer-joined'; id: PeerId; name: string }
  | { type: 'peer-left'; id: PeerId }
  | { type: 'peer-muted'; id: PeerId; muted: boolean }
  | { type: 'signal'; from: PeerId; data: unknown }
  | { type: 'host-changed'; id: PeerId }
  | { type: 'pin-reset'; pin: string }
  | { type: 'kicked' }
  | { type: 'force-muted' } // the host muted you
  | { type: 'room-locked'; locked: boolean }
  | { type: 'room-ask'; ask: boolean }
  | { type: 'replaced' } // your seat moved to another tab

/** What to show the user for each error code. */
export const ERROR_TEXT: Record<ErrorCode, string> = {
  NOT_FOUND: 'Room not found',
  BAD_PIN: 'Wrong PIN',
  REFUSED: "The host didn't let you in",
  NO_ANSWER: "The host didn't answer. Try again",
  LOCKED: 'Too many wrong PINs. Try again in 5 minutes',
  LOCKED_ROOM: 'Room is locked',
  NAME_TAKEN: 'Someone in this room already has that username',
  FULL: 'Room is full (8 max)',
  RATE_LIMITED: 'Too many tries. Wait a minute',
  BAD_REQUEST: 'Something went wrong. Try again',
}
