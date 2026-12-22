import { useEffect, useRef, useState, type ReactNode } from 'react'
import BackButton from '../components/BackButton'
import type { PeerId } from '../lib/protocol'
import type { Room } from '../lib/room'
import { keyName } from '../lib/settings'
import styles from './RoomPage.module.css'

type Props = {
  room: Room
  myName: string
  /** Colours of the half you came from (see index.css). */
  scheme: 'light' | 'dark'
  /** Who's talking right now. */
  speaking: ReadonlySet<PeerId>
  /** How loud each person is for you, in % (100 if not set). */
  volumes: Readonly<Record<PeerId, number>>
  /** The gear menu's contents (built by App, which owns the settings). */
  settingsPanel: ReactNode
  /** Push-to-talk key (e.g. "Space"), or null when push-to-talk is off. */
  pushToTalk: string | null
  /** Push-to-talk: key or mic button held right now. */
  talking: boolean
  /** The connection dropped and we're trying to get back in. */
  reconnecting: boolean
  onTalk: (talking: boolean) => void
  onToggleMute: () => void
  onLeave: () => void
  onVolume: (id: PeerId, percent: number) => void
  // Host only:
  onForceMute: (id: PeerId) => void
  onKick: (id: PeerId) => void
  onNewPin: () => void
  onLock: (locked: boolean) => void
  onAnswerKnock: (id: PeerId, allow: boolean) => void
}

/** A room holds 8, you included. */
const MAX_OTHERS = 7

type Person = { id: PeerId; name: string; muted: boolean; isMe: boolean }

/**
 * The room: everyone's username, big and stacked. Whoever is talking shows at
 * full strength; everyone else fades back. Every name is the same size however
 * many people there are. You're first, then everyone in the order they joined.
 *
 * Tap someone else's name to open their controls in the bottom bar: volume for
 * everyone, plus MUTE and KICK for the host.
 */
export default function RoomPage(props: Props) {
  const { room, myName, scheme, speaking, volumes } = props
  const isHost = room.hostId === room.myId
  const ptt = props.pushToTalk
  const people: Person[] = [
    { id: room.myId, name: myName, muted: room.myMuted, isMe: true },
    ...room.peers.map((p) => ({ ...p, isMe: false })),
  ]

  const [selectedId, setSelectedId] = useState<PeerId | null>(null)
  const [showSettings, setShowSettings] = useState(false)
  // Exit was tapped: the bottom bar asks "LEAVE ROOM?" before you go.
  const [leaving, setLeaving] = useState(false)
  // If they leave while selected, the panel simply closes.
  const selected = room.peers.find((p) => p.id === selectedId) ?? null

  // Keyboard: M = mute/unmute, E = leave (asks first; LEAVE gets focus, so
  // E then Enter leaves and Escape cancels). Only while the normal bottom bar
  // shows, never while typing in a field or with Ctrl/Alt/Cmd, and not when
  // that key is your push-to-talk key. M does nothing in push-to-talk mode:
  // holding the key is how you talk there.
  const barShowing = !selected && !leaving && !props.reconnecting
  const { onToggleMute } = props
  useEffect(() => {
    if (!barShowing) return
    const onKey = (e: KeyboardEvent) => {
      if (e.repeat || e.ctrlKey || e.altKey || e.metaKey || e.code === ptt) return
      const t = e.target as HTMLElement | null
      if (t?.closest('input, textarea, select, [contenteditable="true"]')) return
      if (e.code === 'KeyM' && !ptt) {
        e.preventDefault()
        onToggleMute()
      } else if (e.code === 'KeyE') {
        e.preventDefault()
        setLeaving(true)
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [barShowing, ptt, onToggleMute])

  // Escape closes the panel.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return
      setSelectedId(null)
      setShowSettings(false)
      setLeaving(false)
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])

  return (
    <main className={`${styles.room} ${scheme}`}>
      <header className={styles.bar}>
        <div className={styles.code}>
          {/* The lock shows for everyone while the host has the room locked. */}
          {/* Code and PIN share one width: their first and last letters line up. */}
          <span className={styles.codeBlock}>
            <span className={styles.codeLine}>
              <Spread text={room.code} />
              {room.locked && <LockIcon />}
            </span>
            {isHost && room.pin && (
              <span className={styles.pin}>
                <Spread text={`PIN ${room.pin}`} />
              </span>
            )}
          </span>
          {isHost && room.pin && (
            <>
              <HostRow
                code={room.code}
                pin={room.pin}
                locked={room.locked}
                onNewPin={props.onNewPin}
                onLock={props.onLock}
              />
            </>
          )}
        </div>
        <button
          className={styles.gear}
          onClick={() => setShowSettings(!showSettings)}
          aria-label="Settings"
          aria-expanded={showSettings}
        >
          <GearIcon />
        </button>
      </header>

      {/* Always there, so screen readers announce new requests. */}
      <ul className={styles.knocks} aria-live="polite" aria-label="Asking to join">
        {room.knocks.map((k) => (
          <li key={k.id} className={styles.knock}>
            <span className={styles.knockText}>
              <span className={styles.knockName}>{k.name}</span> WANTS TO JOIN
            </span>
            <span className={styles.knockButtons}>
              <button
                className={styles.button}
                onClick={() => props.onAnswerKnock(k.id, false)}
                aria-label={`Refuse ${k.name}`}
              >
                REFUSE
              </button>
              <button
                className={`${styles.button} ${styles.fill}`}
                onClick={() => props.onAnswerKnock(k.id, true)}
                disabled={room.peers.length >= MAX_OTHERS}
                aria-label={`Let ${k.name} in`}
              >
                {room.peers.length >= MAX_OTHERS ? 'ROOM FULL' : 'LET IN'}
              </button>
            </span>
          </li>
        ))}
      </ul>

      {/* The names, with the gear menu beside them when it's open
          (on a phone there's no room beside them, so it slides over them). */}
      <div className={styles.middle}>
        <div className={styles.stage}>
          <ul className={styles.names}>
            {people.map((p) => (
              <Name
                key={p.id}
                person={p}
                isHost={p.id === room.hostId}
                speaking={speaking.has(p.id)}
                volume={volumes[p.id] ?? 100}
                selected={p.id === selected?.id}
                onSelect={() => {
              setLeaving(false)
              setSelectedId(p.id === selectedId ? null : p.id)
            }}
              />
            ))}
          </ul>
        </div>
        {showSettings && (
          <aside className={styles.side}>
            <div className={styles.sideTop}>
              <BackButton inline onClick={() => setShowSettings(false)} />
              <span>SETTINGS</span>
            </div>
            {props.settingsPanel}
          </aside>
        )}
      </div>

      <footer className={`${styles.controls} ${selected || leaving ? styles.open : ''}`}>
        {props.reconnecting ? (
          // Voice may well keep working meanwhile (it goes peer to peer).
          <div className={styles.panel} role="status">
            <p className={styles.ask}>RECONNECTING…</p>
            <p className={styles.small}>CONNECTION DROPPED. HOLD ON</p>
          </div>
        ) : leaving ? (
          <div className={styles.panel}>
            <p className={styles.ask}>LEAVE ROOM?</p>
            {isHost && room.peers.length > 0 && (
              <p className={styles.small}>SOMEONE ELSE BECOMES HOST</p>
            )}
            <div className={styles.buttons}>
              <button className={styles.button} onClick={() => setLeaving(false)}>
                CANCEL
              </button>
              {/* No red allowed: an icon, clear wording and a filled button. */}
              {/* Focused when the question opens, so Enter leaves (keyboard users). */}
              <button className={`${styles.button} ${styles.fill}`} onClick={props.onLeave} autoFocus>
                <span className={styles.buttonIcon}>
                  <ExitIcon />
                </span>
                LEAVE
              </button>
            </div>
          </div>
        ) : selected ? (
          <PersonPanel
            // A fresh panel per person, so a half-done KICK? doesn't carry over.
            key={selected.id}
            person={selected}
            isHost={isHost}
            volume={volumes[selected.id] ?? 100}
            onVolume={(v) => props.onVolume(selected.id, v)}
            onForceMute={() => props.onForceMute(selected.id)}
            onKick={() => {
              props.onKick(selected.id)
              setSelectedId(null)
            }}
            onClose={() => setSelectedId(null)}
          />
        ) : (
          // Mic and exit, the same size, centred together.
          <div className={styles.barRow}>
            {ptt ? (
              // Push-to-talk: hold the button (handy on phones, no keyboard).
              // Holding unmutes you if you were muted (see talk() in App).
              <HoldToTalk
                off={room.myMuted || !props.talking}
                keyLabel={keyName(ptt)}
                onTalk={props.onTalk}
              />
            ) : (
              <button
                className={styles.mic}
                onClick={props.onToggleMute}
                aria-label={room.myMuted ? 'Unmute' : 'Mute'}
                aria-pressed={room.myMuted}
                aria-keyshortcuts="M"
              >
                <MicIcon off={room.myMuted} />
                <span className={`${styles.micHint} keyboardOnly`} aria-hidden="true">
                  M
                </span>
              </button>
            )}
            <button
              className={styles.mic}
              onClick={() => {
                setSelectedId(null)
                setLeaving(true)
              }}
              aria-label="Leave room"
              aria-keyshortcuts="E"
            >
              <ExitIcon />
              <span className={`${styles.micHint} keyboardOnly`} aria-hidden="true">
                E
              </span>
            </button>
          </div>
        )}
      </footer>
    </main>
  )
}

/** The mic button in push-to-talk mode: talking only while it's held down. */
function HoldToTalk(props: { off: boolean; keyLabel: string; onTalk: (talking: boolean) => void }) {
  const { onTalk } = props
  const held = useRef(false)

  function hold(on: boolean) {
    if (on === held.current) return
    held.current = on
    onTalk(on)
  }

  // The button can vanish while it's held (LEAVE ROOM? or RECONNECTING takes
  // its place). It then never hears you let go, so stop talking right away.
  // An effect's returned function runs when the component is removed.
  useEffect(
    () => () => {
      if (held.current) onTalk(false)
      held.current = false
    },
    [onTalk],
  )

  return (
    <button
      className={styles.mic}
      onPointerDown={() => hold(true)}
      onPointerUp={() => hold(false)}
      onPointerLeave={() => hold(false)}
      onPointerCancel={() => hold(false)}
      onContextMenu={(e) => e.preventDefault()} // long-press menu on phones
      aria-label="Hold to talk"
    >
      <MicIcon off={props.off} />
      <span className={styles.micHint}>
        HOLD<span className="keyboardOnly"> {props.keyLabel}</span>
      </span>
    </button>
  )
}

function Name(props: {
  person: Person
  isHost: boolean
  speaking: boolean
  volume: number
  selected: boolean
  onSelect: () => void
}) {
  const { person, isHost, speaking, volume, selected } = props
  const tags = [
    person.isMe && 'YOU',
    isHost && 'HOST',
    person.muted && 'MUTED',
    volume !== 100 && `VOL ${volume}%`,
  ].filter(Boolean)
  const classes = [
    styles.person,
    speaking && styles.speaking,
    person.muted && styles.muted,
    selected && styles.selected,
  ]
  const label = <span className={styles.name}>{person.name}</span>
  return (
    <li className={classes.filter(Boolean).join(' ')}>
      {/* Your own name isn't tappable: your controls are the mic button. */}
      {person.isMe ? (
        label
      ) : (
        <button className={styles.nameButton} onClick={props.onSelect} aria-expanded={selected}>
          {label}
        </button>
      )}
      {tags.length > 0 && <span className={styles.tags}>{tags.join(' · ')}</span>}
    </li>
  )
}

/** The bottom bar while someone is selected. */
function PersonPanel(props: {
  person: { name: string; muted: boolean }
  isHost: boolean
  volume: number
  onVolume: (percent: number) => void
  onForceMute: () => void
  onKick: () => void
  onClose: () => void
}) {
  const { person, isHost, volume } = props
  const [confirmKick, setConfirmKick] = useState(false)

  if (confirmKick) {
    return (
      <div className={styles.panel}>
        <p className={styles.ask}>KICK {person.name}?</p>
        <p className={styles.small}>THE ROOM GETS A NEW PIN</p>
        <div className={styles.buttons}>
          <button className={styles.button} onClick={() => setConfirmKick(false)}>
            CANCEL
          </button>
          <button className={`${styles.button} ${styles.fill}`} onClick={props.onKick}>
            KICK
          </button>
        </div>
      </div>
    )
  }

  return (
    <div className={styles.panel}>
      <div className={styles.panelTop}>
        <span>{person.name}</span>
        <button className={styles.close} onClick={props.onClose} aria-label="Close">
          ✕
        </button>
      </div>
      <label className={styles.volume}>
        <span className={styles.small}>VOLUME</span>
        <input
          type="range"
          min={0}
          max={200}
          step={10}
          value={volume}
          onChange={(e) => props.onVolume(Number(e.target.value))}
        />
        <span className={styles.small}>{volume}%</span>
      </label>
      {isHost && (
        <div className={styles.buttons}>
          {/* Once muted, only they can unmute, so the button just says so. */}
          <button className={styles.button} onClick={props.onForceMute} disabled={person.muted}>
            {person.muted ? 'MUTED' : 'MUTE'}
          </button>
          {/* No red allowed: KICK stands out with a thicker outline. */}
          <button className={`${styles.button} ${styles.strong}`} onClick={() => setConfirmKick(true)}>
            KICK
          </button>
        </div>
      )}
    </div>
  )
}

function HostRow(props: {
  code: string
  pin: string
  locked: boolean
  onNewPin: () => void
  onLock: (locked: boolean) => void
}) {
  return (
    <span className={styles.hostRow}>
      <button className={styles.tiny} onClick={props.onNewPin}>
        NEW PIN
      </button>
      <button
        className={`${styles.tiny} ${props.locked ? styles.tinyOn : ''}`}
        onClick={() => props.onLock(!props.locked)}
        aria-pressed={props.locked}
      >
        {props.locked ? 'UNLOCK' : 'LOCK'}
      </button>
      {/* Host only: only the host knows the PIN, so only their link works. */}
      <InviteButton code={props.code} pin={props.pin} />
    </span>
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
    <button className={styles.tiny} onClick={copy}>
      {copied ? 'COPIED' : 'INVITE'}
    </button>
  )
}

/** A door with an arrow going out of it: leave. */
/** Text with its letters spread evenly across the full width of the line,
 *  so lines of different lengths start and end at the same place.
 *  Screen readers get the plain text. */
function Spread(props: { text: string }) {
  return (
    <>
      <span className={styles.srOnly}>{props.text}</span>
      <span className={styles.spread} aria-hidden="true">
        {[...props.text].map((ch, i) => (
          <span key={i}>{ch === ' ' ? '\u00a0' : ch}</span>
        ))}
      </span>
    </>
  )
}

function ExitIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4" />
      <path d="M16 17l5-5-5-5M21 12H9" />
    </svg>
  )
}

/** A gear (cog): opens settings. */
function GearIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <circle cx="12" cy="12" r="3" />
      <path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z" />
    </svg>
  )
}

/** A padlock, shown next to the code while the room is locked. */
function LockIcon() {
  return (
    <svg className={styles.lock} viewBox="0 0 24 24" role="img" aria-label="Locked">
      <rect x="5" y="11" width="14" height="10" rx="2" />
      <path d="M8 11V7a4 4 0 0 1 8 0v4" />
    </svg>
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
