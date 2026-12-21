import styles from './BackButton.module.css'

/** A small ← in the top-left corner. Takes the colour of the text around it. */
export default function BackButton({ onClick }: { onClick: () => void }) {
  return (
    <button className={styles.back} onClick={onClick} aria-label="Back">
      <svg viewBox="0 0 24 24" aria-hidden="true">
        <path d="M19 12H5M11 18l-6-6 6-6" />
      </svg>
    </button>
  )
}
