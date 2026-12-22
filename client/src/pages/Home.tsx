import { useState } from 'react'
import BackButton from '../components/BackButton'
import type { Invite } from '../lib/invite'
import CreateForm from './CreateForm'
import JoinForm from './JoinForm'
import styles from './Home.module.css'

type Props = {
  /** True while waiting for the server; buttons ignore taps meanwhile. */
  busy: boolean
  /** A message from the last attempt, e.g. "Wrong PIN". Empty if none. */
  error: string
  onClearError: () => void
  onCreate: (name: string) => void
  onJoin: (code: string, pin: string, name: string) => void
  /** Opened from an invite link: start with JOIN open and filled in. */
  invite: Invite | null
}

type Section = 'create' | 'join'

/**
 * The home page: two halves, CREATE and JOIN. Tapping one makes it fill the
 * screen in its own colour, with a ← in the corner to go back.
 */
export default function Home({ busy, error, onClearError, onCreate, onJoin, invite }: Props) {
  const [open, setOpen] = useState<Section | null>(invite ? 'join' : null)

  function close() {
    setOpen(null)
    onClearError()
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
            <CreateForm
              busy={busy}
              serverError={error}
              onEdit={onClearError}
              onCreate={onCreate}
              onClose={close}
            />
          </>
        ) : (
          <button
            className={styles.fill}
            onClick={() => setOpen('create')}
            tabIndex={open ? -1 : 0}
          >
            <span className={styles.label}>
              CREATE <br />
              ROOM
            </span>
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
              invite={invite}
            />
          </>
        ) : (
          <button
            className={styles.fill}
            onClick={() => setOpen('join')}
            tabIndex={open ? -1 : 0}
          >
            <span className={styles.label}>
              JOIN <br />
              ROOM
            </span>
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
