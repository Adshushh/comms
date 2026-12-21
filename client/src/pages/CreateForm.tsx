import { useState, type FormEvent, type KeyboardEvent } from 'react'
import { MAX_NAME_LENGTH, loadName } from '../lib/name'
import styles from './Form.module.css'

type Props = {
  busy: boolean
  /** Error from the server, e.g. "Can't reach the server". */
  serverError: string
  onEdit: () => void
  onCreate: (name: string) => void
  onClose: () => void
}

/** The open CREATE panel: your name and a GO button that makes the room. */
export default function CreateForm({ busy, serverError, onEdit, onCreate, onClose }: Props) {
  // Start with the name used last time (empty on a first visit).
  const [name, setName] = useState(loadName)

  function submit(e: FormEvent) {
    e.preventDefault()
    if (!busy) onCreate(name)
  }

  function keyDown(e: KeyboardEvent) {
    if (e.key === 'Escape') onClose()
  }

  return (
    <form className={styles.form} onSubmit={submit} onKeyDown={keyDown} noValidate>
      <input
        className={`${styles.input} ${styles.text}`}
        value={name}
        onChange={(e) => {
          setName(e.target.value)
          onEdit()
        }}
        placeholder="NAME"
        aria-label="Your name (optional)"
        maxLength={MAX_NAME_LENGTH}
        autoFocus
        autoComplete="nickname"
        spellCheck={false}
      />

      <button type="submit" className={styles.go}>
        {busy ? '…' : 'GO'}
      </button>
      <p className={styles.error} role="alert">
        {serverError}
      </p>
    </form>
  )
}
