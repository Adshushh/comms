import { useEffect } from 'react'
import styles from './TabClash.module.css'

type Props = {
  code: string
  onUseHere: () => void
  onCancel: () => void
  /** Only in local development (so two tabs can test voice). */
  onJoinAnyway?: () => void
}

/** "You're already in this room in another tab": use it here, or cancel. */
export default function TabClash(props: Props) {
  const { onCancel } = props

  // Escape = cancel.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && onCancel()
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [onCancel])

  return (
    <div className={`${styles.screen} dark`} role="alertdialog" aria-labelledby="clash-title">
      <div className={styles.box}>
        <TabsIcon />
        <p className={styles.code}>{props.code}</p>
        <h1 id="clash-title" className={styles.title}>
          YOU'RE ALREADY IN THIS ROOM IN ANOTHER TAB
        </h1>
        <p className={styles.hint}>USE HERE MOVES YOU TO THIS TAB. THE OTHER ONE LEAVES.</p>
        <div className={styles.buttons}>
          <button className={styles.button} onClick={props.onCancel}>
            CANCEL
          </button>
          <button className={`${styles.button} ${styles.fill}`} onClick={props.onUseHere} autoFocus>
            USE HERE
          </button>
        </div>
        {props.onJoinAnyway && (
          <button className={styles.anyway} onClick={props.onJoinAnyway}>
            JOIN ANYWAY (DEV ONLY)
          </button>
        )}
      </div>
    </div>
  )
}

/** Two overlapping windows: "another tab". */
function TabsIcon() {
  return (
    <svg className={styles.icon} viewBox="0 0 24 24" aria-hidden="true">
      <rect x="3" y="7" width="14" height="12" rx="2" />
      <path d="M7 7V5a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-2" />
    </svg>
  )
}
