// Stops you being in the same room twice from one browser (two tabs = you'd
// hear yourself echo back). The server can't tell two tabs from two people,
// so the tabs sort it out among themselves.
//
// BroadcastChannel is a message channel between tabs of the same site in the
// same browser: anything one tab posts, every other tab receives. Nothing
// leaves the browser.
//
// Moving the room to a new tab: the old tab hands over its rejoin ticket and
// the new tab rejoins with it. The server then tells the old tab "replaced",
// and it goes back home. The seat (name, host) moves without ever being
// empty, so a room with one person in it isn't deleted on the way.

/** What the old tab hands over: enough to take its seat. */
export type Seat = { ticket: string; name: string }

type TabMsg =
  | { type: 'who'; code: string } //  "is anyone in room CODE?"
  | { type: 'here'; code: string } // "yes, me"
  | { type: 'take'; code: string } // "I'd like your seat"
  | ({ type: 'seat'; code: string } & Seat) // "here's my ticket"

// Older browsers without it, or with site storage blocked, skip the check.
const channel = openChannel()

function openChannel(): BroadcastChannel | null {
  try {
    return new BroadcastChannel('squack-tabs')
  } catch {
    return null
  }
}

/** The room this tab is in, and its seat. */
let current: ({ code: string } & Seat) | null = null

channel?.addEventListener('message', (e: MessageEvent<TabMsg>) => {
  const msg = e.data
  if (!current || msg.code !== current.code) return
  if (msg.type === 'who') channel.postMessage({ type: 'here', code: msg.code })
  if (msg.type === 'take') channel.postMessage({ type: 'seat', ...current })
})

/** Call when this tab enters a room (with its seat), and with null when it leaves. */
export function setTabRoom(code: string | null, seat?: Seat) {
  current = code && seat ? { code, ...seat } : null
}

/** Post a question and wait up to `ms` for the first matching answer. */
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

/** Is another tab of this browser in room `code`? (Tabs answer in a few ms.) */
export async function inRoomElsewhere(code: string): Promise<boolean> {
  const found = await ask({ type: 'who', code }, (m) => (m.type === 'here' && m.code === code) || null, 250)
  return found === true
}

/** Get the other tab's seat in room `code`, to rejoin with. Null if it's gone. */
export function takeSeat(code: string): Promise<Seat | null> {
  return ask(
    { type: 'take', code },
    (m) => (m.type === 'seat' && m.code === code ? { ticket: m.ticket, name: m.name } : null),
    1000,
  )
}
