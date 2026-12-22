/**
 * Ask the browser for a microphone. This is what shows the "Allow
 * microphone?" popup, so it's only called once the server has accepted the
 * code and PIN.
 *
 * `deviceId` picks a specific mic ('' = the default one). Returns the live
 * audio stream, or null if there's no mic or the user said no (they can still
 * listen).
 */
export async function getMic(deviceId = ''): Promise<MediaStream | null> {
  try {
    // Missing on plain-http pages: the try/catch turns that into "no mic".
    return await navigator.mediaDevices.getUserMedia({
      audio: {
        // "ideal": use that mic if it's still plugged in, otherwise any.
        deviceId: deviceId ? { ideal: deviceId } : undefined,
        // Built into the browser, on by default in most, but we say so:
        echoCancellation: true, // don't send back what your speakers play
        noiseSuppression: true, // cut fans, keyboards, background hum
        autoGainControl: true, // even out loud and quiet voices
      },
    })
  } catch {
    return null
  }
}

export type Devices = { inputs: MediaDeviceInfo[]; outputs: MediaDeviceInfo[] }

/**
 * The mics and speakers this computer has. Browsers only give their names
 * after mic permission is granted; before that the list is nearly empty.
 */
export async function listDevices(): Promise<Devices> {
  // Browsers hide the whole mic API on plain-http pages (not localhost).
  if (!navigator.mediaDevices) return { inputs: [], outputs: [] }
  const all = await navigator.mediaDevices.enumerateDevices()
  return {
    inputs: all.filter((d) => d.kind === 'audioinput' && d.label),
    outputs: all.filter((d) => d.kind === 'audiooutput' && d.label),
  }
}

/** Choosing the speaker needs AudioContext.setSinkId: Chrome and Edge, not Safari or Firefox yet. */
export const canPickSpeaker = 'setSinkId' in AudioContext.prototype
