import styles from './BackButton.module.css'

/**
 * A small ← in the top-left corner. Takes the colour of the text around it.
 * `inline` puts it in the normal flow instead (e.g. at the top of a panel).
 */
export default function BackButton(props: { onClick: () => void; inline?: boolean }) {
  return (
    <button
      className={`${styles.back} ${props.inline ? styles.inline : ''}`}
      onClick={props.onClick}
      aria-label="Back"
    >
      <svg viewBox="0 0 24 24" aria-hidden="true">
        <path d="M19 12H5M11 18l-6-6 6-6" />
      </svg>
    </button>
  )
}
