import { useEffect, useRef, useState } from 'react'
import type { Devices } from '../lib/mic'
import { keyName, type Settings } from '../lib/settings'
import styles from './SettingsPanel.module.css'

type Props = {
  settings: Settings
  /** The colours showing right now (the theme setting may still be "follow"). */
  scheme: 'light' | 'dark'
  devices: Devices
  hasMic: boolean
  canPickSpeaker: boolean
  /** False when there's no relay to hide behind (running locally). */
  canHideIp: boolean
  /** Your mic's loudness right now, 0–1. */
  micLevel: () => number
  onChange: (change: Partial<Settings>) => void
  /** Do newcomers have to be let in? null = you're not the host, so it's not shown. */
  ask: boolean | null
  onAsk: (ask: boolean) => void
}

/** The gear menu: mic volume (with a level bar), devices, push-to-talk, hide my IP, theme. */
export default function SettingsPanel(props: Props) {
  const { settings, devices, hasMic, canPickSpeaker } = props
  const hidden = settings.hideIp ?? props.canHideIp // not chosen = on if possible

  return (
    <div className={styles.panel}>
      {props.ask !== null && (
        <section className={styles.section}>
          <span className={styles.label}>NEW PEOPLE</span>
          <Segments
            label="New people"
            options={[
              ['JUST JOIN', !props.ask, () => props.onAsk(false)],
              ['ASK FIRST', props.ask, () => props.onAsk(true)],
            ]}
          />
          <span className={styles.hint}>
            {props.ask
              ? 'THEY WAIT UNTIL YOU LET THEM IN'
              : 'ANYONE WITH THE PIN CAN WALK IN'}
          </span>
        </section>
      )}

      <section className={styles.section}>
        <span className={styles.label}>MIC VOLUME</span>
        <div className={styles.row}>
          <input
            type="range"
            min={0}
            max={200}
            step={10}
            value={settings.micVolume}
            onChange={(e) => props.onChange({ micVolume: Number(e.target.value) })}
            disabled={!hasMic}
            aria-label="Mic volume"
          />
          <span className={styles.value}>{settings.micVolume}%</span>
        </div>
        <LevelBar level={props.micLevel} />
        <span className={styles.hint}>
          {hasMic ? 'THE BAR MOVES WHEN YOU TALK' : 'NO MIC ACCESS: ALLOW IT IN THE BROWSER AND REJOIN'}
        </span>
      </section>

      <section className={styles.section}>
        <span className={styles.label}>MICROPHONE</span>
        <DevicePicker
          devices={devices.inputs}
          value={settings.inputId}
          disabled={!hasMic}
          onChange={(inputId) => props.onChange({ inputId })}
        />
      </section>

      <section className={styles.section}>
        <span className={styles.label}>SPEAKER</span>
        <DevicePicker
          devices={devices.outputs}
          value={settings.outputId}
          disabled={!canPickSpeaker}
          onChange={(outputId) => props.onChange({ outputId })}
        />
        {!canPickSpeaker && (
          <span className={styles.hint}>
            THIS BROWSER CAN'T SWITCH SPEAKERS. USE YOUR DEVICE'S SOUND SETTINGS
          </span>
        )}
      </section>

      <section className={styles.section}>
        <span className={styles.label}>PUSH TO TALK</span>
        <Segments
          label="Push to talk"
          options={[
            ['OFF', !settings.pushToTalk, () => props.onChange({ pushToTalk: false })],
            ['ON', settings.pushToTalk, () => props.onChange({ pushToTalk: true })],
          ]}
        />
        {settings.pushToTalk && (
          <>
            <div className="keyboardOnly">
              <KeyPicker value={settings.pttKey} onChange={(pttKey) => props.onChange({ pttKey })} />
            </div>
            <span className={styles.hint}>
              HOLD <span className="keyboardOnly">THE KEY, OR HOLD </span>THE MIC BUTTON TO TALK
            </span>
          </>
        )}
      </section>

      <section className={styles.section}>
        <span className={styles.label}>HIDE MY IP</span>
        <Segments
          label="Hide my IP"
          options={[
            ['OFF', !hidden, () => props.onChange({ hideIp: false })],
            ['ON', hidden, () => props.onChange({ hideIp: true })],
          ]}
        />
        <span className={styles.hint}>
          {hidden && !props.canHideIp
            ? 'NO RELAY AVAILABLE: TURN THIS OFF TO TALK'
            : hidden
              ? 'YOUR VOICE GOES THROUGH A RELAY. OFF MAY CUT THE DELAY, BUT SHOWS YOUR IP TO THE ROOM'
              : 'PEOPLE IN THE ROOM CAN SEE YOUR IP'}
        </span>
      </section>

      <section className={styles.section}>
        <span className={styles.label}>THEME</span>
        <Segments
          label="Theme"
          options={(['dark', 'light'] as const).map((t) => [
            t.toUpperCase(),
            props.scheme === t,
            () => props.onChange({ theme: t }),
          ])}
        />
      </section>
    </div>
  )
}

/** A row of choices (DARK | LIGHT, OFF | ON); the chosen one in swapped colours. */
function Segments(props: { label: string; options: [string, boolean, () => void][] }) {
  return (
    <div className={styles.segments} role="radiogroup" aria-label={props.label}>
      {props.options.map(([text, on, pick]) => (
        <button key={text} role="radio" aria-checked={on} className={on ? styles.on : ''} onClick={pick}>
          {text}
        </button>
      ))}
    </div>
  )
}

/** Shows the push-to-talk key; tap it, then press any key to change it. */
function KeyPicker(props: { value: string; onChange: (code: string) => void }) {
  const [waiting, setWaiting] = useState(false)

  useEffect(() => {
    if (!waiting) return
    const onKey = (e: KeyboardEvent) => {
      // Catch it first (capture), so nothing else reacts to this key press.
      e.preventDefault()
      e.stopPropagation()
      if (e.code !== 'Escape') props.onChange(e.code) // Escape = keep the old key
      setWaiting(false)
    }
    window.addEventListener('keydown', onKey, { capture: true })
    return () => window.removeEventListener('keydown', onKey, { capture: true })
  }, [waiting, props])

  return (
    <button
      className={`${styles.pickerButton} ${waiting ? styles.pickerOpen : ''}`}
      onClick={() => setWaiting(true)}
    >
      <span className={styles.pickerText}>
        {waiting ? 'PRESS A KEY…' : `KEY: ${keyName(props.value)}`}
      </span>
    </button>
  )
}

/**
 * A dropdown for mics and speakers. Built by hand (a button and a list)
 * because the browser's own <select> can't be styled to match the app.
 */
function DevicePicker(props: {
  devices: MediaDeviceInfo[]
  value: string
  disabled: boolean
  onChange: (id: string) => void
}) {
  const [open, setOpen] = useState(false)
  const box = useRef<HTMLDivElement>(null)

  // The browser lists its own "default" entry too; our DEFAULT already covers it.
  const options = [
    { id: '', label: 'DEFAULT' },
    ...props.devices
      .filter((d) => d.deviceId !== 'default')
      .map((d) => ({ id: d.deviceId, label: tidyLabel(d.label) })),
  ]
  // A saved device that's unplugged now shows as DEFAULT.
  const current = options.find((o) => o.id === props.value) ?? options[0]

  // Tapping anywhere outside closes it.
  useEffect(() => {
    if (!open) return
    const onDown = (e: PointerEvent) => {
      if (!box.current?.contains(e.target as Node)) setOpen(false)
    }
    document.addEventListener('pointerdown', onDown)
    return () => document.removeEventListener('pointerdown', onDown)
  }, [open])

  function pick(id: string) {
    props.onChange(id)
    setOpen(false)
  }

  return (
    <div
      ref={box}
      className={styles.picker}
      onKeyDown={(e) => {
        // Escape closes just the list, not the whole settings menu.
        if (e.key === 'Escape' && open) {
          e.stopPropagation()
          setOpen(false)
        }
      }}
    >
      <button
        className={`${styles.pickerButton} ${open ? styles.pickerOpen : ''}`}
        onClick={() => setOpen(!open)}
        disabled={props.disabled}
        aria-haspopup="listbox"
        aria-expanded={open}
      >
        <span className={styles.pickerText}>{current.label}</span>
        <svg className={styles.chevron} viewBox="0 0 24 24" aria-hidden="true">
          <path d="M6 9l6 6 6-6" />
        </svg>
      </button>
      {open && (
        <ul className={styles.list} role="listbox">
          {options.map((o) => (
            <li key={o.id}>
              <button
                role="option"
                aria-selected={o.id === current.id}
                className={o.id === current.id ? styles.chosen : ''}
                onClick={() => pick(o.id)}
              >
                {o.label}
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}

/** "Built-in Audio Analog Stereo (046d:0825)" → "BUILT-IN AUDIO ANALOG STEREO". */
function tidyLabel(label: string): string {
  return label.replace(/\s*\([0-9a-f]{4}:[0-9a-f]{4}\)$/i, '').toUpperCase()
}

/**
 * A bar showing how loud your mic is. It updates every screen frame by
 * changing the bar's width directly, rather than re-drawing the whole panel
 * through React 60 times a second.
 */
function LevelBar({ level }: { level: () => number }) {
  const fill = useRef<HTMLSpanElement>(null)
  useEffect(() => {
    let frame = 0
    const tick = () => {
      // Speech is quiet in raw numbers (~0.01–0.2), so scale it up to fill the bar.
      const width = Math.min(100, Math.sqrt(level()) * 180)
      if (fill.current) fill.current.style.width = `${width}%`
      frame = requestAnimationFrame(tick)
    }
    tick()
    return () => cancelAnimationFrame(frame)
  }, [level])
  return (
    <span className={styles.meter} aria-hidden="true">
      <span ref={fill} />
    </span>
  )
}
