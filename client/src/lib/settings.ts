// saved in the browser only

import { readStored, store } from './storage'

export type Settings = {
  // 0-200
  micVolume: number
  // '' = default
  inputId: string
  // rnnoise instead of the browser's noise removal
  strongNoise: boolean
  outputId: string
  // null = follow create/join colours
  theme: 'light' | 'dark' | null
  pushToTalk: boolean
  // KeyboardEvent.code
  pttKey: string
  // null = on if there's a relay
  hideIp: boolean | null
  // used when creating a room
  askToJoin: boolean
}

const KEY = 'squack:settings'
const DEFAULTS: Settings = {
  micVolume: 100,
  inputId: '',
  strongNoise: true,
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
    return DEFAULTS // broken json
  }
}

export function saveSettings(settings: Settings) {
  store(KEY, JSON.stringify(settings))
}

// KeyV -> V, Digit1 -> 1
export function keyName(code: string): string {
  return code.replace(/^Key|^Digit/, '').replace(/([a-z])([A-Z])/g, '$1 $2').toUpperCase()
}
