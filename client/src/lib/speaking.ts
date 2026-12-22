import type { PeerId } from './protocol'

// found by trying it out
const THRESHOLD = 0.02
// so it doesn't flicker between words
const HOLD_MS = 300
const CHECK_EVERY_MS = 100

// checks how loud everyone is 10 times a second
export class SpeakingDetector {
  private ctx = new AudioContext()
  private meters = new Map<PeerId, { analyser: AnalyserNode; lastLoud: number }>()
  private speaking = new Set<PeerId>()
  private timer: number
  private onChange: (speaking: ReadonlySet<PeerId>) => void

  constructor(onChange: (speaking: ReadonlySet<PeerId>) => void) {
    this.onChange = onChange
    void this.ctx.resume() // browsers pause audio until you tap the page
    this.timer = window.setInterval(() => this.check(), CHECK_EVERY_MS)
  }

  add(id: PeerId, stream: MediaStream) {
    this.remove(id)
    const analyser = this.ctx.createAnalyser()
    analyser.fftSize = 512
    this.ctx.createMediaStreamSource(stream).connect(analyser)
    this.meters.set(id, { analyser, lastLoud: 0 })
  }

  remove(id: PeerId) {
    this.meters.get(id)?.analyser.disconnect()
    this.meters.delete(id)
  }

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
      // rms
      let sum = 0
      for (const s of samples) sum += s * s
      if (Math.sqrt(sum / samples.length) > THRESHOLD) meter.lastLoud = now
      if (now - meter.lastLoud < HOLD_MS) next.add(id)
    }
    // only update when something changed
    const changed =
      next.size !== this.speaking.size || [...next].some((id) => !this.speaking.has(id))
    if (changed) {
      this.speaking = next
      this.onChange(next)
    }
  }
}
