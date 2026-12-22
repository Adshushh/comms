// Settings from the gear menu, remembered in the browser between visits
// (like the username). Only this browser knows them; nothing goes to the server.

import { readStored, store } from './storage'

export type Settings = {
  /** How loud your mic is sent, 0–200 (%). */
  micVolume: number
  /** Chosen microphone and speaker ('' = the browser's default). */
  inputId: string
  outputId: string
  /** null = follow CREATE (light) / JOIN (dark) until you pick one. */
  theme: 'light' | 'dark' | null
  /** Push-to-talk: the mic only sends while `pttKey` (or the mic button) is held. */
  pushToTalk: boolean
  /** Which key, as KeyboardEvent.code ("Space", "KeyV", ...). */
  pttKey: string
  /**
   * Send all audio through the relay, so people in the room see its address
   * and not yours. null = not chosen: on wherever there's a relay.
   */
  hideIp: boolean | null
  /** For rooms you create: do newcomers have to be let in by you? */
  askToJoin: boolean
}

const KEY = 'squack:settings'
const DEFAULTS: Settings = {
  micVolume: 100,
  inputId: '',
  outputId: '',
  theme: null,
  pushToTalk: false,
  pttKey: 'Space',
  hideIp: null,
  askToJoin: false,
}

export function loadSettings(): Settings {
  try {
    return { ...DEFAULTS, ...JSON.parse(readStored(KEY) ?? '{}') }
  } catch {
    return DEFAULTS // unreadable: start fresh
  }
}

export function saveSettings(settings: Settings) {
  store(KEY, JSON.stringify(settings))
}

/** "KeyV" → "V", "Digit1" → "1", "Space" → "SPACE": how a key is shown on screen. */
export function keyName(code: string): string {
  return code.replace(/^Key|^Digit/, '').replace(/([a-z])([A-Z])/g, '$1 $2').toUpperCase()
}
