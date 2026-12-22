// Reloading the page shouldn't throw you out of the room.
//
// When a page reloads, its WebSocket just closes (no LEAVE), so the server
// keeps the seat for 20 seconds, the same as for a dropped connection. If the
// new page still has the rejoin ticket, it can take the seat straight back.
//
// sessionStorage is like localStorage but per tab: it survives a reload, and
// it's gone when the tab is closed. So closing the tab still leaves the room
// (after the 20 s), and a different tab never picks up this tab's seat.

const KEY = 'squack:seat'

export type SavedSeat = {
  code: string
  ticket: string
  name: string
  /** The room's colours, so the room looks the same after the reload. */
  scheme: 'light' | 'dark'
}

export function saveSeat(seat: SavedSeat) {
  try {
    sessionStorage.setItem(KEY, JSON.stringify(seat))
  } catch {
    // Storage off (some private modes): reload just won't keep you in.
  }
}

export function loadSeat(): SavedSeat | null {
  try {
    const seat = JSON.parse(sessionStorage.getItem(KEY) ?? 'null') as SavedSeat | null
    return seat?.code && seat.ticket ? seat : null
  } catch {
    return null
  }
}

export function clearSeat() {
  try {
    sessionStorage.removeItem(KEY)
  } catch {
    // nothing to clear
  }
}
