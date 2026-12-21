import { useState } from 'react'
import BackButton from '../components/BackButton'
import type { PeerId } from '../lib/protocol'
import type { Room } from '../lib/room'
import styles from './RoomPage.module.css'

type Props = {
  room: Room
  myName: string
  /** Colours of the half you came from (see index.css). */
  scheme: 'light' | 'dark'
  /** Who's talking right now. Filled in once voice is added. */
  speaking?: ReadonlySet<PeerId>
  onToggleMute: () => void
  onLeave: () => void
}

type Person = { id: PeerId; name: string; muted: boolean; isMe: boolean }

const NOBODY: ReadonlySet<PeerId> = new Set()

/**
 * The room: everyone's username, big and stacked. Whoever is talking shows at
 * full strength; everyone else fades back. Every name is the same size however
 * many people there are. You're first, then everyone in the order they joined.
 */
export default function RoomPage({
  room,
  myName,
  scheme,
  speaking = NOBODY,
  onToggleMute,
  onLeave,
}: Props) {
  const people: Person[] = [
    { id: room.myId, name: myName, muted: room.myMuted, isMe: true },
    ...room.peers.map((p) => ({ ...p, isMe: false })),
  ]

  return (
    <main className={`${styles.room} ${scheme}`}>
      <header className={styles.bar}>
        <BackButton onClick={onLeave} />
        <div className={styles.code}>
          <span>{room.code}</span>
          {room.pin && <span className={styles.pin}>PIN {room.pin}</span>}
        </div>
        {/* Host only: only the host knows the PIN, so only their link works. */}
        {room.pin ? <InviteButton code={room.code} pin={room.pin} /> : <span />}
      </header>

      <ul className={styles.names}>
        {people.map((p) => (
          <Name
            key={p.id}
            person={p}
            isHost={p.id === room.hostId}
            speaking={speaking.has(p.id)}
          />
        ))}
      </ul>

      <footer className={styles.controls}>
        <button
          className={`${styles.mic} ${room.myMuted ? styles.micOff : ''}`}
          onClick={onToggleMute}
          aria-label={room.myMuted ? 'Unmute' : 'Mute'}
          aria-pressed={room.myMuted}
        >
          <MicIcon off={room.myMuted} />
        </button>
      </footer>
    </main>
  )
}

function Name(props: { person: Person; isHost: boolean; speaking: boolean }) {
  const { person, isHost, speaking } = props
  const tags = [person.isMe && 'YOU', isHost && 'HOST', person.muted && 'MUTED'].filter(Boolean)
  const classes = [styles.person, speaking && styles.speaking, person.muted && styles.muted]
  return (
    <li className={classes.filter(Boolean).join(' ')}>
      <span className={styles.name}>{person.name}</span>
      {tags.length > 0 && <span className={styles.tags}>{tags.join(' · ')}</span>}
    </li>
  )
}

/** Copies the invite link, with the PIN after the "#" (never sent to the server). */
function InviteButton({ code, pin }: { code: string; pin: string }) {
  const [copied, setCopied] = useState(false)

  async function copy() {
    const link = `${location.origin}/${code}#${pin}`
    await navigator.clipboard.writeText(link)
    setCopied(true)
    setTimeout(() => setCopied(false), 1500)
  }

  return (
    <button className={styles.invite} onClick={copy}>
      {copied ? 'COPIED' : 'INVITE'}
    </button>
  )
}

/** A microphone, with a slash through it when muted. */
function MicIcon({ off }: { off: boolean }) {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <rect x="9" y="3" width="6" height="11" rx="3" />
      <path d="M5 11a7 7 0 0 0 14 0M12 18v3" />
      {off && <path d="M4 4l16 16" />}
    </svg>
  )
}
