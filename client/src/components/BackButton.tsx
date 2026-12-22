import styles from './BackButton.module.css'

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
