import { useState } from 'react'
import BackButton from '../components/BackButton'
import { gridFor, useIsWide } from '../lib/layout'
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
 * The room: the screen splits into one block per person, username in the
 * centre. You're always the first block, then everyone in the order they joined.
 */
export default function RoomPage({
  room,
  myName,
  scheme,
  speaking = NOBODY,
  onToggleMute,
  onLeave,
}: Props) {
  const wide = useIsWide()
  const people: Person[] = [
    { id: room.myId, name: myName, muted: room.myMuted, isMe: true },
    ...room.peers.map((p) => ({ ...p, isMe: false })),
  ]

  const layout = gridFor(people.length, wide)

  return (
    <main className={`${styles.room} ${scheme}`}>
      {/* Top bar: the blocks start below it, so nothing covers them. */}
      <header className={styles.bar}>
        <BackButton onClick={onLeave} />
        <div className={styles.code}>
          <span>{room.code}</span>
          {room.pin && <span className={styles.pin}>PIN {room.pin}</span>}
        </div>
        <InviteButton code={room.code} pin={room.pin} />
      </header>

      {/* One flat grid: React keeps each person's block (by `key`) when the
          layout changes, so only someone who just joined fades in. */}
      <div
        className={styles.grid}
        style={{
          gridTemplateColumns: `repeat(${layout.columns}, 1fr)`,
          gridTemplateRows: `repeat(${layout.rows}, 1fr)`,
          ['--most' as string]: layout.most,
        }}
      >
        {people.map((p, i) => (
          <Block
            key={p.id}
            person={p}
            span={layout.spans[i]}
            isHost={p.id === room.hostId}
            speaking={speaking.has(p.id)}
          />
        ))}
      </div>

      {/* Bottom bar, for the same reason. */}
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

function Block(props: { person: Person; span: number; isHost: boolean; speaking: boolean }) {
  const { person, span, isHost, speaking } = props
  const tags = [person.isMe && 'YOU', isHost && 'HOST', person.muted && 'MUTED'].filter(Boolean)
  const classes = [
    styles.block,
    speaking && styles.speaking,
    person.muted && styles.muted,
  ]
  return (
    <div className={classes.filter(Boolean).join(' ')} style={{ gridColumn: `span ${span}` }}>
      <span className={styles.name}>{person.name}</span>
      {tags.length > 0 && <span className={styles.tags}>{tags.join(' · ')}</span>}
    </div>
  )
}

/** Copies the invite link. The host's link includes the PIN after the "#". */
function InviteButton({ code, pin }: { code: string; pin: string | null }) {
  const [copied, setCopied] = useState(false)

  async function copy() {
    const link = `${location.origin}/${code}${pin ? `#${pin}` : ''}`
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
