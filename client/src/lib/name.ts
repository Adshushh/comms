// The username, remembered in the browser between visits.

const KEY = 'comms:name'
/** Same limit the server enforces. */
export const MAX_NAME_LENGTH = 12

/**
 * Usernames are letters A-Z and digits 0-9 only, in capitals: "ad esh!" → "ADESH".
 * The server applies the same rule, so this just shows people the result as they type.
 */
export function cleanName(raw: string): string {
  return raw
    .toUpperCase()
    .replace(/[^A-Z0-9]/g, '')
    .slice(0, MAX_NAME_LENGTH)
}

/** The username used last time, or '' on a first visit. */
export function loadName(): string {
  return cleanName(localStorage.getItem(KEY) ?? '')
}

/** Remember the username for next time (localStorage survives closing the tab). */
export function saveName(name: string) {
  localStorage.setItem(KEY, cleanName(name))
}

/** What the room shows: the username, or "GUEST" if it's blank (as the server does). */
export function displayName(name: string): string {
  return cleanName(name) || 'GUEST'
}
