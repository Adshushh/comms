import type { ClientMsg, ServerMsg } from './protocol'

export type Connection = {
  send: (msg: ClientMsg) => void
  close: () => void
}

/** The server lives at /ws on the same address as the page (wss:// on https). */
function serverUrl(): string {
  const scheme = location.protocol === 'https:' ? 'wss' : 'ws'
  return `${scheme}://${location.host}/ws`
}

/**
 * Open a WebSocket to the signaling server.
 *
 * Returns a Promise: it resolves once the socket is open, or rejects if the
 * server can't be reached. (`await openConnection(...)` waits for that, like
 * `await` in Python's asyncio.)
 *
 * `onMessage` runs for every message from the server; `onClose` runs once if
 * the connection drops later (not when we call `close()` ourselves).
 */
export function openConnection(
  onMessage: (msg: ServerMsg) => void,
  onClose: () => void,
): Promise<Connection> {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(serverUrl())
    let opened = false
    let closedByUs = false

    ws.onopen = () => {
      opened = true
      resolve({
        send: (msg) => ws.send(JSON.stringify(msg)),
        close: () => {
          closedByUs = true
          ws.close()
        },
      })
    }

    ws.onmessage = (event) => onMessage(JSON.parse(event.data) as ServerMsg)

    ws.onclose = () => {
      if (!opened) reject(new Error('could not connect'))
      else if (!closedByUs) onClose()
    }
  })
}

/**
 * Wait `ms` before trying the server again, but stop waiting as soon as the
 * tab is shown again or the network comes back: a background tab's timers
 * can be slowed to once a minute, and the user looking at the tab is the
 * moment it matters most.
 */
export function retryPause(ms: number): Promise<void> {
  return new Promise((resolve) => {
    const timer = setTimeout(done, ms)
    function onShow() {
      if (document.visibilityState === 'visible') done()
    }
    function done() {
      clearTimeout(timer)
      document.removeEventListener('visibilitychange', onShow)
      window.removeEventListener('online', done)
      resolve()
    }
    document.addEventListener('visibilitychange', onShow)
    window.addEventListener('online', done)
  })
}
