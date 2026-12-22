import { useState, type FormEvent, type KeyboardEvent } from 'react'
import { MAX_NAME_LENGTH, cleanName, loadName } from '../lib/name'
import styles from './Form.module.css'

type Props = {
  busy: boolean
  serverError: string
  onEdit: () => void
  onCreate: (name: string) => void
  onClose: () => void
}

export default function CreateForm({ busy, serverError, onEdit, onCreate, onClose }: Props) {
  const [name, setName] = useState(loadName)
  const [error, setError] = useState('')

  function submit(e: FormEvent) {
    e.preventDefault()
    if (busy) return
    if (!name) return setError('Enter a username')
    onCreate(name)
  }

  function keyDown(e: KeyboardEvent) {
    if (e.key === 'Escape') onClose()
  }

  return (
    <form className={styles.form} onSubmit={submit} onKeyDown={keyDown} noValidate>
      <input
        className={styles.input}
        value={name}
        onChange={(e) => {
          setName(cleanName(e.target.value))
          setError('')
          onEdit()
        }}
        placeholder="USERNAME"
        aria-label="Username"
        maxLength={MAX_NAME_LENGTH}
        autoFocus
        autoComplete="nickname"
        autoCapitalize="characters"
        spellCheck={false}
      />

      <button type="submit" className={styles.go}>
        {busy ? '…' : 'GO'}
      </button>
      <p className={styles.error} role="alert">
        {error || serverError}
      </p>
    </form>
  )
}
