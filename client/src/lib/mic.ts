/**
 * Ask the browser for the microphone. This is what shows the "Allow
 * microphone?" popup, so it's only called once the server has accepted the
 * code and PIN.
 *
 * Returns the live audio stream, or null if there's no mic or the user said no
 * (they can still listen).
 */
export async function getMic(): Promise<MediaStream | null> {
  try {
    return await navigator.mediaDevices.getUserMedia({
      audio: {
        // Built into the browser, all on by default in most, but we say so:
        echoCancellation: true, // don't send back what your speakers play
        noiseSuppression: true, // cut fans, keyboards, background hum
        autoGainControl: true, // even out loud and quiet voices
      },
    })
  } catch {
    return null
  }
}
