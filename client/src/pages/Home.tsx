import styles from './Home.module.css'

/** The home page: two halves, CREATE and JOIN. Nothing else. */
export default function Home() {
  return (
    <main className={styles.home}>
      <button className={`${styles.half} ${styles.create}`}>CREATE</button>
      <button className={`${styles.half} ${styles.join}`}>JOIN</button>
    </main>
  )
}
