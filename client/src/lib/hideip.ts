import type { SignalData } from './voice'

// "Hide my IP". Normally two browsers talk directly, so each one learns the
// other's IP address. With this on, our audio goes through the relay (TURN)
// and the other side only ever sees the relay's address.

/**
 * The last check before a setup message leaves: keep only relay addresses.
 * The browser is already told to use nothing else (iceTransportPolicy), but
 * one slip here would give the address away, so we don't rely on that alone.
 * Returns null if there's nothing left to send.
 */
export function withoutMyIp(data: SignalData): SignalData | null {
  if ('sdp' in data) {
    // An offer sent a second time lists the addresses found so far.
    const lines = (data.sdp.sdp ?? '').split('\r\n')
    const kept = lines.filter((l) => !l.startsWith('a=candidate:') || isRelay(l))
    return { ...data, sdp: { type: data.sdp.type, sdp: kept.map(blankSource).join('\r\n') } }
  }
  const { candidate = '' } = data.candidate
  if (candidate && !isRelay(candidate)) return null
  return { ...data, candidate: { ...data.candidate, candidate: blankSource(candidate) } }
}

function isRelay(candidate: string): boolean {
  return / typ relay\b/.test(candidate)
}

/**
 * A relay address can also mention where it was reached from, which is us
 * ("raddr 203.0.113.7 rport 50000"). It's only there for debugging: blank it.
 */
function blankSource(line: string): string {
  return line.replace(/ raddr \S+ rport \d+/, ' raddr 0.0.0.0 rport 0')
}
