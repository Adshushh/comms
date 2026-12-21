// The display name, remembered in the browser between visits.

const KEY = 'comms:name'
/** Same limit the server enforces. */
export const MAX_NAME_LENGTH = 24

/** The name used last time, or '' on a first visit. */
export function loadName(): string {
  return localStorage.getItem(KEY) ?? ''
}

/** Remember the name for next time (localStorage survives closing the tab). */
export function saveName(name: string) {
  localStorage.setItem(KEY, name.trim())
}

/** What the room shows: the name, or "Guest" if it's blank (as the server does). */
export function displayName(name: string): string {
  return name.trim() || 'Guest'
}
