// links look like /KXMRP#4821. the part after # never reaches the server

export type Invite = { code: string; pin: string }

const CODE_PATH = /^\/([A-HJ-NP-Z]{5})\/?$/i
const PIN_HASH = /^#(\d{4})$/

// also resets the address to / so the pin isn't left on screen
function readInvite(): Invite | null {
  const code = CODE_PATH.exec(location.pathname)?.[1]
  if (!code) return null
  const pin = PIN_HASH.exec(location.hash)?.[1] ?? ''
  history.replaceState(null, '', '/')
  return { code: code.toUpperCase(), pin }
}

// has to be outside a component, react can run those twice
export const INVITE = readInvite()
