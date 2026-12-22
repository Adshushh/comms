import { readStored, store } from './storage'

const KEY = 'squack:name'
// same as the server
export const MAX_NAME_LENGTH = 12

// A-Z and 0-9 only, server does the same
export function cleanName(raw: string): string {
  return raw
    .toUpperCase()
    .replace(/[^A-Z0-9]/g, '')
    .slice(0, MAX_NAME_LENGTH)
}

export function loadName(): string {
  return cleanName(readStored(KEY) ?? '')
}

export function saveName(name: string) {
  store(KEY, cleanName(name))
}
