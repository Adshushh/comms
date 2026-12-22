// stay in the room after a reload. the server keeps the seat for 60s,
// so save the ticket and rejoin with it.
// sessionStorage because it's per tab and goes away when the tab closes

const KEY = 'squack:seat'

export type SavedSeat = {
  code: string
  ticket: string
  name: string
  scheme: 'light' | 'dark'
}

export function saveSeat(seat: SavedSeat) {
  try {
    sessionStorage.setItem(KEY, JSON.stringify(seat))
  } catch {
    // storage blocked, reload just won't rejoin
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
