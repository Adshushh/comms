import type { PeerId } from './protocol'

/** Loudness (0–1) above which someone counts as talking. Tuned by ear. */
const THRESHOLD = 0.02
/** Keep showing "speaking" this long after they go quiet, so it doesn't flicker between words. */
const HOLD_MS = 300
const CHECK_EVERY_MS = 100

/**
 * Works out who's talking by measuring how loud each audio stream is, ten
 * times a second, with the Web Audio API (the browser's built-in sound toolkit).
 * Calls `onChange` with everyone currently talking whenever that changes.
 */
export class SpeakingDetector {
  private ctx = new AudioContext()
  private meters = new Map<PeerId, { analyser: AnalyserNode; lastLoud: number }>()
  private speaking = new Set<PeerId>()
  private timer: number
  private onChange: (speaking: ReadonlySet<PeerId>) => void

  constructor(onChange: (speaking: ReadonlySet<PeerId>) => void) {
    this.onChange = onChange
    void this.ctx.resume() // browsers start audio "paused" until the page has been tapped
    this.timer = window.setInterval(() => this.check(), CHECK_EVERY_MS)
  }

  /** Start watching someone's audio (or our own mic). */
  add(id: PeerId, stream: MediaStream) {
    this.remove(id)
    const analyser = this.ctx.createAnalyser()
    analyser.fftSize = 512
    // Only measures the sound; it isn't played from here.
    this.ctx.createMediaStreamSource(stream).connect(analyser)
    this.meters.set(id, { analyser, lastLoud: 0 })
  }

  remove(id: PeerId) {
    this.meters.get(id)?.analyser.disconnect()
    this.meters.delete(id)
  }

  /** How loud someone is right now, 0–1 (for the mic level bar). */
  level(id: PeerId): number {
    const meter = this.meters.get(id)
    if (!meter) return 0
    const samples = new Float32Array(512)
    meter.analyser.getFloatTimeDomainData(samples)
    let sum = 0
    for (const s of samples) sum += s * s
    return Math.sqrt(sum / samples.length)
  }

  close() {
    clearInterval(this.timer)
    void this.ctx.close()
  }

  private check() {
    const now = performance.now()
    const samples = new Float32Array(512)
    const next = new Set<PeerId>()
    for (const [id, meter] of this.meters) {
      meter.analyser.getFloatTimeDomainData(samples)
      // RMS: the usual "how loud" number, the square root of the mean of the squares.
      let sum = 0
      for (const s of samples) sum += s * s
      if (Math.sqrt(sum / samples.length) > THRESHOLD) meter.lastLoud = now
      if (now - meter.lastLoud < HOLD_MS) next.add(id)
    }
    // Only re-draw the page when someone started or stopped talking.
    const changed =
      next.size !== this.speaking.size || [...next].some((id) => !this.speaking.has(id))
    if (changed) {
      this.speaking = next
      this.onChange(next)
    }
  }
}
