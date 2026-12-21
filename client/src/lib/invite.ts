// Invite links look like https://<site>/KXMRP#4821: the room code is the
// path, the PIN is the "#fragment". Browsers never send the fragment to the
// server, so the PIN can't end up in server logs. A link with only the code
// asks for the PIN.

export type Invite = { code: string; pin: string }

/** Room codes: 5 letters, A-Z without I and O. */
const CODE_PATH = /^\/([A-HJ-NP-Z]{5})\/?$/i
const PIN_HASH = /^#(\d{4})$/

/**
 * Read the invite from the address bar, if this page was opened from one.
 * Then tidy the address back to "/", so the PIN isn't left on screen (or in
 * a screenshot) and leaving the room doesn't land on the link again.
 */
function readInvite(): Invite | null {
  const code = CODE_PATH.exec(location.pathname)?.[1]
  if (!code) return null
  const pin = PIN_HASH.exec(location.hash)?.[1] ?? ''
  history.replaceState(null, '', '/')
  return { code: code.toUpperCase(), pin }
}

/**
 * Read once, when the app first loads. (Not inside a component: React may
 * run component code twice in development, and the second time the address
 * would already be tidied.)
 */
export const INVITE = readInvite()
