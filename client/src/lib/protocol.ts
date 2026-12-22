// keep in sync with server/src/protocol.rs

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

// browser to server
export type ClientMsg =
  | { type: 'create'; name: string; ask: boolean }
  | { type: 'join'; code: string; pin: string; name: string }
  | { type: 'signal'; to: PeerId; data: unknown }
  | { type: 'mute'; muted: boolean }
  | { type: 'kick'; id: PeerId } // host only, also changes the pin
  | { type: 'force-mute'; id: PeerId } // host only
  | { type: 'reset-pin' }
  | { type: 'lock'; locked: boolean } // host only
  | { type: 'set-ask'; ask: boolean } // host only
  | { type: 'answer-knock'; id: PeerId; allow: boolean } // host only
  | { type: 'rejoin'; code: string; ticket: string }
  | { type: 'leave' }

// server to browser
export type ServerMsg =
  | {
      type: 'created'
      code: string
      pin: string
      id: PeerId
      iceServers: IceServer[]
      // for rejoin, keep it secret
      ticket: string
    }
  | {
      type: 'joined' // reply to join and rejoin
      code: string
      id: PeerId
      hostId: PeerId
      peers: PeerInfo[]
      iceServers: IceServer[]
      ticket: string
      muted: boolean
      locked: boolean
      ask: boolean
    }
  | { type: 'waiting' } // host has to approve first
  | { type: 'knock'; id: PeerId; name: string } // only the host gets these two
  | { type: 'knock-gone'; id: PeerId }
  | { type: 'error'; error: ErrorCode }
  | { type: 'peer-joined'; id: PeerId; name: string }
  | { type: 'peer-left'; id: PeerId }
  | { type: 'peer-muted'; id: PeerId; muted: boolean }
  | { type: 'signal'; from: PeerId; data: unknown }
  | { type: 'host-changed'; id: PeerId }
  | { type: 'pin-reset'; pin: string }
  | { type: 'kicked' }
  | { type: 'force-muted' }
  | { type: 'room-locked'; locked: boolean }
  | { type: 'room-ask'; ask: boolean }
  | { type: 'replaced' } // moved to another tab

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
