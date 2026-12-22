import type { SignalData } from './voice'

// hide my ip: audio goes through the relay so others only see the relay's address

// iceTransportPolicy already does this but check again, one slip would leak the ip
export function withoutMyIp(data: SignalData): SignalData | null {
  if ('sdp' in data) {
    // an offer that's sent again has candidates inside it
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

// raddr is our own address
function blankSource(line: string): string {
  return line.replace(/ raddr \S+ rport \d+/, ' raddr 0.0.0.0 rport 0')
}
