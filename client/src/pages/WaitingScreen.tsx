import { useEffect } from 'react'
// Same look as the "already in another tab" screen.
import styles from './TabClash.module.css'

/** You have the right PIN, but the host has to let you in. */
export default function WaitingScreen(props: { code: string; onCancel: () => void }) {
  const { onCancel } = props

  // Escape = cancel.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && onCancel()
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [onCancel])

  return (
    <div className={`${styles.screen} dark`} role="dialog" aria-labelledby="waiting-title">
      <div className={styles.box}>
        <KnockIcon />
        <p className={styles.code}>{props.code}</p>
        <h1 id="waiting-title" className={styles.title} role="status">
          WAITING FOR THE HOST TO LET YOU IN
        </h1>
        <p className={styles.hint}>KEEP THIS PAGE OPEN. YOU'LL JOIN AUTOMATICALLY.</p>
        <div className={styles.buttons}>
          <button className={styles.button} onClick={onCancel} autoFocus>
            CANCEL
          </button>
        </div>
      </div>
    </div>
  )
}

/** A closed door. */
function KnockIcon() {
  return (
    <svg className={styles.icon} viewBox="0 0 24 24" aria-hidden="true">
      <path d="M6 21V5a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v16M3 21h18M14.5 12v1" />
    </svg>
  )
}
