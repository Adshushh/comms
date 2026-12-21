import { useState } from 'react'
import JoinForm from './JoinForm'
import styles from './Home.module.css'

type Props = {
  onCreate: () => void
  onJoin: (code: string, pin: string) => void
}

/** The home page: two halves, CREATE and JOIN. Tapping JOIN opens the form. */
export default function Home({ onCreate, onJoin }: Props) {
  const [joining, setJoining] = useState(false)

  return (
    <main className={`${styles.home} ${joining ? styles.joining : ''}`}>
      <button className={`${styles.half} ${styles.create}`} onClick={onCreate}>
        <span className={styles.label}>CREATE</span>
      </button>

      <section className={`${styles.half} ${styles.join}`}>
        {joining ? (
          <JoinForm onJoin={onJoin} onClose={() => setJoining(false)} />
        ) : (
          <button className={styles.fill} onClick={() => setJoining(true)}>
            <span className={styles.label}>JOIN</span>
          </button>
        )}
      </section>
    </main>
  )
}
