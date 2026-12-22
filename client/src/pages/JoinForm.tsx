import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent } from 'react'
import type { Invite } from '../lib/invite'
import { MAX_NAME_LENGTH, cleanName, loadName } from '../lib/name'
import styles from './Form.module.css'

// no I or O
const NOT_CODE_LETTER = /[^A-HJ-NP-Z]/g
const CODE_LENGTH = 5
const PIN_LENGTH = 4

type Props = {
  busy: boolean
  serverError: string
  onEdit: () => void
  onJoin: (code: string, pin: string, name: string) => void
  onClose: () => void
  invite?: Invite | null
}

export default function JoinForm({ busy, serverError, onEdit, onJoin, onClose, invite }: Props) {
  const [code, setCode] = useState(invite?.code ?? '')
  const [pin, setPin] = useState(invite?.pin ?? '')
  const [name, setName] = useState(loadName)
  const [error, setError] = useState('')
  const pinInput = useRef<HTMLInputElement>(null)
  const nameInput = useRef<HTMLInputElement>(null)
  const goButton = useRef<HTMLButtonElement>(null)

  // focus the first empty field, or GO if everything is filled
  useEffect(() => {
    if (!invite) return
    if (!invite.pin) pinInput.current?.focus()
    else if (!loadName()) nameInput.current?.focus()
    else goButton.current?.focus()
  }, [invite])

  function changeCode(raw: string) {
    const clean = raw.toUpperCase().replace(NOT_CODE_LETTER, '').slice(0, CODE_LENGTH)
    setCode(clean)
    setError('')
    onEdit()
    if (clean.length === CODE_LENGTH) pinInput.current?.focus()
  }

  function changePin(raw: string) {
    const clean = raw.replace(/\D/g, '').slice(0, PIN_LENGTH)
    setPin(clean)
    setError('')
    onEdit()
    if (clean.length === PIN_LENGTH) nameInput.current?.focus()
  }

  function submit(e: FormEvent) {
    e.preventDefault()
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
        autoFocus={!invite}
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
        inputMode="numeric" // number pad on phones
        autoComplete="off"
      />
      <input
        ref={nameInput}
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
        autoComplete="nickname"
        autoCapitalize="characters"
        spellCheck={false}
      />

      <button ref={goButton} type="submit" className={styles.go}>
        {busy ? '…' : 'GO'}
      </button>
      <p className={styles.error} role="alert">
        {error || serverError}
      </p>
    </form>
  )
}
