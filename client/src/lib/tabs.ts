// stops the same room being open in two tabs (you'd hear yourself).
// the server can't tell tabs apart from people, so the tabs talk to each other.
// when moving to a new tab, the old one gives its ticket and the new one rejoins
// with it. that way the room is never empty in between.

export type Seat = { ticket: string; name: string }

type TabMsg =
  | { type: 'who'; code: string } // anyone in this room?
  | { type: 'here'; code: string } // yes
  | { type: 'take'; code: string } // give me your seat
  | ({ type: 'seat'; code: string } & Seat) // here's the ticket

// null if not supported or blocked
const channel = openChannel()

function openChannel(): BroadcastChannel | null {
  try {
    return new BroadcastChannel('squack-tabs')
  } catch {
    return null
  }
}

let current: ({ code: string } & Seat) | null = null

channel?.addEventListener('message', (e: MessageEvent<TabMsg>) => {
  const msg = e.data
  if (!current || msg.code !== current.code) return
  if (msg.type === 'who') channel.postMessage({ type: 'here', code: msg.code })
  if (msg.type === 'take') channel.postMessage({ type: 'seat', ...current })
})

export function setTabRoom(code: string | null, seat?: Seat) {
  current = code && seat ? { code, ...seat } : null
}

// first matching answer, or null after ms
function ask<T>(question: TabMsg, answer: (msg: TabMsg) => T | null, ms: number) {
  return new Promise<T | null>((resolve) => {
    if (!channel) return resolve(null)
    const onMsg = (e: MessageEvent<TabMsg>) => {
      const found = answer(e.data)
      if (found !== null) finish(found)
    }
    const timer = setTimeout(() => finish(null), ms)
    function finish(found: T | null) {
      clearTimeout(timer)
      channel!.removeEventListener('message', onMsg)
      resolve(found)
    }
    channel.addEventListener('message', onMsg)
    channel.postMessage(question)
  })
}

export async function inRoomElsewhere(code: string): Promise<boolean> {
  const found = await ask({ type: 'who', code }, (m) => (m.type === 'here' && m.code === code) || null, 250)
  return found === true
}

export function takeSeat(code: string): Promise<Seat | null> {
  return ask(
    { type: 'take', code },
    (m) => (m.type === 'seat' && m.code === code ? { ticket: m.ticket, name: m.name } : null),
    1000,
  )
}
