/**
 * A volume knob, 0–200%, that never crackles.
 *
 * Digital sound has a ceiling. Turn someone who's already loud up to 200% and
 * the tops of the waves are cut off flat ("clipping"), which sounds harsh. So
 * above 100% the sound also goes through a limiter: quiet parts get louder as
 * asked, loud parts are held just under the ceiling. It looks 6 ms ahead to
 * do that, so at 100% and below it's left out and costs no delay.
 */
export class Volume {
  /** Plug the sound in here. */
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

  /** 1 = as it came, 2 = twice as loud. */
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

/** Hold back anything louder than this (0 dB is the ceiling)... */
const LIMIT_DB = -2
/** ...letting through only 1 dB for every 20 above it. */
const LIMIT_RATIO = 20

/**
 * Browsers make everything a bit louder after a DynamicsCompressor, by an
 * amount fixed in the Web Audio standard: (1 / its gain at 0 dB) ^ 0.6.
 * We undo it, so moving from 100% to 110% isn't a jump.
 */
function makeupGain(thresholdDb: number, ratio: number): number {
  const reductionDb = thresholdDb - thresholdDb / ratio
  return 10 ** ((-reductionDb / 20) * 0.6)
}
