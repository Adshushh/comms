import styles from './Home.module.css'

/** The home page: two halves, CREATE and JOIN. Nothing else. */
export default function Home() {
  return (
    <main className={styles.home}>
      <button className={`${styles.half} ${styles.create}`}>
        <span className={styles.label}>CREATE</span>
      </button>
      <button className={`${styles.half} ${styles.join}`}>
        <span className={styles.label}>JOIN</span>
      </button>
    </main>
  )
}
