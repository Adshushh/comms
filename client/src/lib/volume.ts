// 0-200% volume. above 100% it goes through a limiter so loud voices don't crackle.
// the limiter adds 6ms so it's skipped at 100% and below
export class Volume {
  readonly input: GainNode
  private limiter: DynamicsCompressorNode
  private trim: GainNode
  private output: AudioNode
  private limiting = false

  constructor(ctx: AudioContext, output: AudioNode) {
    this.output = output
    this.input = ctx.createGain()
    this.limiter = ctx.createDynamicsCompressor()
    this.limiter.threshold.value = LIMIT_DB
    this.limiter.knee.value = 0
    this.limiter.ratio.value = LIMIT_RATIO
    this.limiter.attack.value = 0.002
    this.limiter.release.value = 0.1
    this.trim = ctx.createGain()
    this.trim.gain.value = 1 / makeupGain(LIMIT_DB, LIMIT_RATIO)
    this.limiter.connect(this.trim).connect(output)
    this.input.connect(output)
  }

  set(volume: number) {
    this.input.gain.value = volume
    const limiting = volume > 1
    if (limiting === this.limiting) return
    this.limiting = limiting
    this.input.disconnect()
    this.input.connect(limiting ? this.limiter : this.output)
  }

  disconnect() {
    this.input.disconnect()
    this.trim.disconnect()
  }
}

// dB
const LIMIT_DB = -2
const LIMIT_RATIO = 20

// browsers add gain after a compressor, this is the formula from the spec.
// undo it or 100% to 110% would be a big jump
function makeupGain(thresholdDb: number, ratio: number): number {
  const reductionDb = thresholdDb - thresholdDb / ratio
  return 10 ** ((-reductionDb / 20) * 0.6)
}
