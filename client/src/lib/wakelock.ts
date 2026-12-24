// keep the screen on during a call, phones only.
// returns a function that lets it turn off again
export function keepScreenOn(): () => void {
  if (!navigator.wakeLock || !matchMedia('(pointer: coarse)').matches) return () => {}
  let lock: WakeLockSentinel | null = null
  let done = false

  const get = async () => {
    if (document.visibilityState !== 'visible') return
    try {
      const next = await navigator.wakeLock.request('screen')
      if (done) void next.release()
      else lock = next
    } catch {
      // low battery or not allowed, the screen just turns off as usual
    }
  }

  void get()
  // the browser drops the lock when you switch apps, so ask again
  document.addEventListener('visibilitychange', get)
  return () => {
    done = true
    document.removeEventListener('visibilitychange', get)
    void lock?.release()
  }
}
