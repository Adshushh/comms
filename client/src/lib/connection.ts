import type { ClientMsg, ServerMsg } from './protocol'

// without this a dead network can keep us waiting for minutes
const CONNECT_TIMEOUT_MS = 8000

export type Connection = {
  send: (msg: ClientMsg) => void
  close: () => void
}

function serverUrl(): string {
  const scheme = location.protocol === 'https:' ? 'wss' : 'ws'
  return `${scheme}://${location.host}/ws`
}

// resolves when the socket opens. onClose only runs if it drops by itself,
// not when we close it
export function openConnection(
  onMessage: (msg: ServerMsg) => void,
  onClose: () => void,
): Promise<Connection> {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(serverUrl())
    let opened = false
    let closedByUs = false
    const timer = setTimeout(() => {
      reject(new Error('timed out'))
      ws.close()
    }, CONNECT_TIMEOUT_MS)

    ws.onopen = () => {
      opened = true
      clearTimeout(timer)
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
      clearTimeout(timer)
      if (!opened) reject(new Error('could not connect'))
      else if (!closedByUs) onClose()
    }
  })
}

// stops waiting early if the tab is opened again or the network is back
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
