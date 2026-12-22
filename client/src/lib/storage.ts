// localStorage, but it never throws. Some browsers block site storage (a
// privacy setting, some private modes), and then even *looking* at
// `localStorage` is an error, which would blank the whole page. Without
// storage everything still works; it just isn't remembered.

export function readStored(key: string): string | null {
  try {
    return localStorage.getItem(key)
  } catch {
    return null
  }
}

export function store(key: string, value: string) {
  try {
    localStorage.setItem(key, value)
  } catch {
    // Blocked or full: not remembered, that's all.
  }
}
