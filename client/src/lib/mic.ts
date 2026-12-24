// shows the mic popup. null = no mic or they said no
// browserNoise off when rnnoise does it, using both muffles the voice
export async function getMic(deviceId = '', browserNoise = true): Promise<MediaStream | null> {
  try {
    // mediaDevices doesn't exist on plain http, catch handles it
    return await navigator.mediaDevices.getUserMedia({
      audio: {
        // falls back to any mic if this one is unplugged
        deviceId: deviceId ? { ideal: deviceId } : undefined,
        echoCancellation: true,
        noiseSuppression: browserNoise,
        autoGainControl: true,
      },
    })
  } catch {
    return null
  }
}

export type Devices = { inputs: MediaDeviceInfo[]; outputs: MediaDeviceInfo[] }

// names are empty until mic permission is given
export async function listDevices(): Promise<Devices> {
  // not there on plain http
  if (!navigator.mediaDevices) return { inputs: [], outputs: [] }
  const all = await navigator.mediaDevices.enumerateDevices()
  return {
    inputs: all.filter((d) => d.kind === 'audioinput' && d.label),
    outputs: all.filter((d) => d.kind === 'audiooutput' && d.label),
  }
}

// not in safari or firefox yet
export const canPickSpeaker =
  typeof AudioContext !== 'undefined' && 'setSinkId' in AudioContext.prototype
