import { useRef, useState, type FormEvent, type KeyboardEvent } from 'react'
import { MAX_NAME_LENGTH, cleanName, loadName } from '../lib/name'
import styles from './Form.module.css'

/** Room codes use A-Z without I and O (they look like 1 and 0). */
const NOT_CODE_LETTER = /[^A-HJ-NP-Z]/g
const CODE_LENGTH = 5
const PIN_LENGTH = 4

type Props = {
  busy: boolean
  /** Error from the server, e.g. "Wrong PIN". */
  serverError: string
  /** Called when the user edits a field, to clear the server error. */
  onEdit: () => void
  onJoin: (code: string, pin: string, name: string) => void
  onClose: () => void
}

/** The open JOIN panel: room code, PIN, your username and a GO button. */
export default function JoinForm({ busy, serverError, onEdit, onJoin, onClose }: Props) {
  // useState = a value React remembers between renders; changing it
  // (setCode) re-draws the component with the new value.
  const [code, setCode] = useState('')
  const [pin, setPin] = useState('')
  const [name, setName] = useState(loadName) // the name used last time
  const [error, setError] = useState('')
  // useRef = a handle to a real <input>, so we can move focus to it.
  const pinInput = useRef<HTMLInputElement>(null)
  const nameInput = useRef<HTMLInputElement>(null)

  function changeCode(raw: string) {
    // Keep only letters a code can contain, uppercased, max 5.
    const clean = raw.toUpperCase().replace(NOT_CODE_LETTER, '').slice(0, CODE_LENGTH)
    setCode(clean)
    setError('')
    onEdit()
    if (clean.length === CODE_LENGTH) pinInput.current?.focus()
  }

  function changePin(raw: string) {
    const clean = raw.replace(/\D/g, '').slice(0, PIN_LENGTH) // \D = "not a digit"
    setPin(clean)
    setError('')
    onEdit()
    if (clean.length === PIN_LENGTH) nameInput.current?.focus()
  }

  function submit(e: FormEvent) {
    e.preventDefault() // stop the browser's default "reload the page" on submit
    if (busy) return
    if (code.length !== CODE_LENGTH) return setError('Enter the 5-letter room code')
    if (pin.length !== PIN_LENGTH) return setError('Enter the 4-digit PIN')
    if (!name) return setError('Enter a username')
    onJoin(code, pin, name)
  }

  function keyDown(e: KeyboardEvent) {
    if (e.key === 'Escape') onClose()
  }

  return (
    <form className={styles.form} onSubmit={submit} onKeyDown={keyDown} noValidate>
      <input
        className={styles.input}
        value={code}
        onChange={(e) => changeCode(e.target.value)}
        placeholder="CODE"
        aria-label="Room code"
        autoFocus
        autoComplete="off"
        autoCapitalize="characters"
        spellCheck={false}
      />
      <input
        ref={pinInput}
        className={styles.input}
        value={pin}
        onChange={(e) => changePin(e.target.value)}
        placeholder="PIN"
        aria-label="PIN"
        inputMode="numeric" // phones show the number pad
        autoComplete="off"
      />
      <input
        ref={nameInput}
        className={styles.input}
        value={name}
        onChange={(e) => {
          setName(cleanName(e.target.value)) // uppercase, A-Z and 0-9 only
          setError('')
          onEdit()
        }}
        placeholder="USERNAME"
        aria-label="Username"
        maxLength={MAX_NAME_LENGTH}
        autoComplete="nickname"
        autoCapitalize="characters"
        spellCheck={false}
      />

      <button type="submit" className={styles.go}>
        {busy ? '…' : 'GO'}
      </button>
      {/* role="alert" makes screen readers announce the error. */}
      <p className={styles.error} role="alert">
        {error || serverError}
      </p>
    </form>
  )
}
