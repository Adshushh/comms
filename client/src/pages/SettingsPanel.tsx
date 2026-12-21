import { useEffect, useRef } from 'react'
import type { Devices } from '../lib/mic'
import type { Settings } from '../lib/settings'
import styles from './SettingsPanel.module.css'

type Props = {
  settings: Settings
  /** The colours showing right now (the theme setting may still be "follow"). */
  scheme: 'light' | 'dark'
  devices: Devices
  hasMic: boolean
  canPickSpeaker: boolean
  /** Your mic's loudness right now, 0–1. */
  micLevel: () => number
  onChange: (change: Partial<Settings>) => void
}

/** The gear menu: mic volume (with a level bar), mic, speaker and theme. */
export default function SettingsPanel(props: Props) {
  const { settings, devices, hasMic, canPickSpeaker } = props

  return (
    <div className={styles.panel}>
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
        <span className={styles.label}>THEME</span>
        <div className={styles.segments} role="radiogroup" aria-label="Theme">
          {(['dark', 'light'] as const).map((t) => (
            <button
              key={t}
              role="radio"
              aria-checked={props.scheme === t}
              className={props.scheme === t ? styles.on : ''}
              onClick={() => props.onChange({ theme: t })}
            >
              {t.toUpperCase()}
            </button>
          ))}
        </div>
      </section>
    </div>
  )
}

function DevicePicker(props: {
  devices: MediaDeviceInfo[]
  value: string
  disabled: boolean
  onChange: (id: string) => void
}) {
  return (
    <select
      className={styles.select}
      value={props.value}
      disabled={props.disabled}
      onChange={(e) => props.onChange(e.target.value)}
    >
      <option value="">DEFAULT</option>
      {props.devices
        // The browser lists its own "default" entry too; ours already covers it.
        .filter((d) => d.deviceId !== 'default')
        .map((d) => (
          <option key={d.deviceId} value={d.deviceId}>
            {d.label.toUpperCase()}
          </option>
        ))}
    </select>
  )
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
