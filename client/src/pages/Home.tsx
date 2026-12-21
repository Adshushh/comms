import { useState } from 'react'
import BackButton from '../components/BackButton'
import JoinForm from './JoinForm'
import styles from './Home.module.css'

type Props = {
  /** True while waiting for the server; buttons ignore taps meanwhile. */
  busy: boolean
  /** A message from the last attempt, e.g. "Wrong PIN". Empty if none. */
  error: string
  onClearError: () => void
  onCreate: () => void
  onJoin: (code: string, pin: string) => void
}

type Section = 'create' | 'join'

/** Matches the CSS transition, so the room appears once the half has grown. */
const EXPAND_MS = 300

/**
 * The home page: two halves, CREATE and JOIN. Tapping one makes it fill the
 * screen in its own colour, with a ← in the corner to go back.
 */
export default function Home({ busy, error, onClearError, onCreate, onJoin }: Props) {
  const [open, setOpen] = useState<Section | null>(null)

  function close() {
    setOpen(null)
    onClearError()
  }

  function openCreate() {
    if (busy) return
    setOpen('create')
    // Let the white half finish growing before the room replaces it.
    const reduceMotion = matchMedia('(prefers-reduced-motion: reduce)').matches
    setTimeout(onCreate, reduceMotion ? 0 : EXPAND_MS)
  }

  /** Class names for one half: its colour scheme, plus "active" if open. */
  const halfClass = (section: Section, scheme: string) =>
    `${styles.half} ${scheme} ${open === section ? styles.active : ''}`

  return (
    <main className={`${styles.home} ${open ? styles.opened : ''}`}>
      <section className={halfClass('create', 'light')}>
        {open === 'create' ? (
          <>
            <BackButton onClick={close} />
            {/* While creating: "…". If it failed: the reason. */}
            <p className={styles.status} role="alert">
              {error || '…'}
            </p>
          </>
        ) : (
          <button className={styles.fill} onClick={openCreate} tabIndex={open ? -1 : 0}>
            <span className={styles.label}>CREATE</span>
          </button>
        )}
      </section>

      <section className={halfClass('join', 'dark')}>
        {open === 'join' ? (
          <>
            <BackButton onClick={close} />
            <JoinForm
              busy={busy}
              serverError={error}
              onEdit={onClearError}
              onJoin={onJoin}
              onClose={close}
            />
          </>
        ) : (
          <button
            className={styles.fill}
            onClick={() => setOpen('join')}
            tabIndex={open ? -1 : 0}
          >
            <span className={styles.label}>JOIN</span>
          </button>
        )}
      </section>

      {/* Messages from a room you were in, e.g. "Connection lost". */}
      {!open && error && (
        <p className={styles.notice} role="alert">
          {error}
        </p>
      )}
    </main>
  )
}
