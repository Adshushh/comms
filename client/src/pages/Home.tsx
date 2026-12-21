import { useState } from 'react'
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

/** The home page: two halves, CREATE and JOIN. Tapping JOIN opens the form. */
export default function Home({ busy, error, onClearError, onCreate, onJoin }: Props) {
  const [joining, setJoining] = useState(false)

  return (
    <main className={`${styles.home} ${joining ? styles.joining : ''}`}>
      <button className={`${styles.half} ${styles.create}`} onClick={() => !busy && onCreate()}>
        <span className={styles.label}>CREATE</span>
      </button>

      <section className={`${styles.half} ${styles.join}`}>
        {joining ? (
          <JoinForm
            busy={busy}
            serverError={error}
            onEdit={onClearError}
            onJoin={onJoin}
            onClose={() => {
              setJoining(false)
              onClearError()
            }}
          />
        ) : (
          <button className={styles.fill} onClick={() => setJoining(true)}>
            <span className={styles.label}>JOIN</span>
          </button>
        )}
      </section>

      {/* Messages not tied to the join form, e.g. "Connection lost". */}
      {!joining && error && (
        <p className={styles.notice} role="alert">
          {error}
        </p>
      )}
    </main>
  )
}
