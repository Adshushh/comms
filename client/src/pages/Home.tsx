import { useState } from 'react'
import BackButton from '../components/BackButton'
import type { Invite } from '../lib/invite'
import CreateForm from './CreateForm'
import JoinForm from './JoinForm'
import styles from './Home.module.css'

type Props = {
  busy: boolean
  error: string
  onClearError: () => void
  onCreate: (name: string) => void
  onJoin: (code: string, pin: string, name: string) => void
  // start with join open
  invite: Invite | null
}

type Section = 'create' | 'join'

export default function Home({ busy, error, onClearError, onCreate, onJoin, invite }: Props) {
  const [open, setOpen] = useState<Section | null>(invite ? 'join' : null)

  function close() {
    setOpen(null)
    onClearError()
  }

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

      {/* like "Connection lost" */}
      {!open && error && (
        <p className={styles.notice} role="alert">
          {error}
        </p>
      )}
    </main>
  )
}
