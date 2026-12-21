import { useRef, useState } from 'react'
import { openConnection, type Connection } from './lib/connection'
import { displayName, saveName } from './lib/name'
import { ERROR_TEXT, type ClientMsg, type ServerMsg } from './lib/protocol'
import { updateRoom, type Room } from './lib/room'
import Home from './pages/Home'
import RoomPage from './pages/RoomPage'

/** Top-level component: owns the server connection and shows home or room. */
export default function App() {
  const [room, setRoom] = useState<Room | null>(null)
  // The room keeps the colours of the half you came from:
  // CREATE (off-white) → "light", JOIN (black) → "dark".
  const [scheme, setScheme] = useState<'light' | 'dark'>('dark')
  const [myName, setMyName] = useState('')
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  // useRef holds a value that isn't drawn on screen, so changing it doesn't
  // re-render. Good for the connection object itself.
  const conn = useRef<Connection | null>(null)
  // Whether we've made it into a room on this connection. A ref, not state,
  // because the message handler needs the current value right away.
  const inRoom = useRef(false)

  /** Back to the home page, closing the connection, with an optional message. */
  function goHome(message = '') {
    conn.current?.close()
    conn.current = null
    inRoom.current = false
    setRoom(null)
    setBusy(false)
    setError(message)
  }

  function handleMessage(msg: ServerMsg) {
    switch (msg.type) {
      case 'created':
        inRoom.current = true
        setScheme('light')
        setRoom({ code: msg.code, myId: msg.id, hostId: msg.id, pin: msg.pin, peers: [], myMuted: false, locked: false })
        setBusy(false)
        break
      case 'joined':
        inRoom.current = true
        setScheme('dark')
        setRoom({
          code: msg.code,
          myId: msg.id,
          hostId: msg.hostId,
          pin: null,
          peers: msg.peers,
          myMuted: false,
          locked: false, // you can only join an unlocked room
        })
        setBusy(false)
        break
      case 'error':
        // Errors during create/join send you back to try again. (Once in a
        // room, errors only come from host actions; those come later.)
        if (!inRoom.current) goHome(ERROR_TEXT[msg.error])
        break
      case 'kicked':
        goHome('You were removed from the room')
        break
      default:
        // Everything else updates the room. `setRoom(fn)` gives us the latest
        // room even if several messages arrive back to back.
        setRoom((current) => current && updateRoom(current, msg))
    }
  }

  /** Connect to the server and send the first message (create or join). */
  async function start(first: ClientMsg & { name: string }) {
    saveName(first.name) // remembered for next time
    setMyName(displayName(first.name))
    setBusy(true)
    setError('')
    try {
      conn.current = await openConnection(handleMessage, () =>
        goHome('Connection lost'),
      )
      conn.current.send(first)
    } catch {
      goHome("Can't reach the server")
    }
  }

  if (room) {
    return (
      <RoomPage
        room={room}
        myName={myName}
        scheme={scheme}
        onToggleMute={() => {
          const muted = !room.myMuted
          conn.current?.send({ type: 'mute', muted }) // the server tells everyone else
          setRoom({ ...room, myMuted: muted })
        }}
        onLeave={() => {
          conn.current?.send({ type: 'leave' })
          goHome()
        }}
      />
    )
  }

  return (
    <Home
      busy={busy}
      error={error}
      onClearError={() => setError('')}
      onCreate={(name) => start({ type: 'create', name })}
      onJoin={(code, pin, name) => start({ type: 'join', code, pin, name })}
    />
  )
}
