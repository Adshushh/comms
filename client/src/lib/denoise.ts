import wasmUrl from '@sapphi-red/web-noise-suppressor/rnnoise.wasm?url'
import simdUrl from '@sapphi-red/web-noise-suppressor/rnnoise_simd.wasm?url'

// rnnoise. in my test it left about 10 dB less noise than the browser's own
// and didn't muffle the voice as much

const TIMEOUT_MS = 3000
let loading: Promise<ArrayBuffer | null> | null = null

// null = can't use it here, so use the browser's noise removal
export function loadDenoiser(): Promise<ArrayBuffer | null> {
  loading ??= load().catch(() => {
    loading = null // try again next time
    return null
  })
  // don't keep people waiting for the mic on slow internet
  const timeout = new Promise<null>((done) => setTimeout(() => done(null), TIMEOUT_MS))
  return Promise.race([loading, timeout])
}

async function load(): Promise<ArrayBuffer | null> {
  // it only works at 48 kHz
  const probe = new AudioContext()
  const rate = probe.sampleRate
  void probe.close()
  if (rate !== 48000 || !probe.audioWorklet) return null
  // imported here because it crashes on load in browsers without AudioWorklet
  const { loadRnnoise } = await import('@sapphi-red/web-noise-suppressor')
  const wasm = await loadRnnoise({ url: wasmUrl, simdUrl })
  // the worklet just goes silent if this fails, so check it here first
  await WebAssembly.compile(wasm)
  return wasm
}
