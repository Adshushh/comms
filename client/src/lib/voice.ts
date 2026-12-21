import type { IceServer, PeerId } from './protocol'

/**
 * The voice "mesh": one RTCPeerConnection (a direct audio line) to every
 * other person in the room. The server only passes the setup messages along;
 * the audio itself goes browser to browser.
 *
 * Setting up a line is a handshake, sent through the server as `signal`s:
 *   1. caller   → offer   ("here's the audio I can send and receive")
 *   2. answerer → answer  ("agreed, here's mine")
 *   3. both     → ICE candidates ("try reaching me at this address")
 * To avoid both sides calling at once, the newcomer calls everyone already in
 * the room; people already there only answer.
 */

/** What travels inside a `signal` message. */
export type SignalData = { sdp: RTCSessionDescriptionInit } | { candidate: RTCIceCandidateInit }

type Line = {
  pc: RTCPeerConnection
  /** Plays their audio. */
  audio: HTMLAudioElement
  /** ICE candidates that arrived before their offer/answer: used once it's in. */
  early: RTCIceCandidateInit[]
}

export class Voice {
  private lines = new Map<PeerId, Line>()
  /** Our mic, or null if we couldn't get one (listen-only). */
  private mic: MediaStream | null
  private iceServers: IceServer[]
  /** Sends a `signal` to one person through the server. */
  private sendSignal: (to: PeerId, data: SignalData) => void
  /** Called with each person's audio as it starts, e.g. to watch who's talking. */
  private onAudio: (id: PeerId, stream: MediaStream) => void

  constructor(
    mic: MediaStream | null,
    iceServers: IceServer[],
    sendSignal: (to: PeerId, data: SignalData) => void,
    onAudio: (id: PeerId, stream: MediaStream) => void,
  ) {
    this.mic = mic
    this.iceServers = iceServers
    this.sendSignal = sendSignal
    this.onAudio = onAudio
  }

  /** We're the newcomer: call someone already in the room. */
  async call(id: PeerId) {
    const { pc } = this.open(id)
    await pc.setLocalDescription(await pc.createOffer())
    this.sendSignal(id, { sdp: pc.localDescription!.toJSON() })
  }

  /** A setup message from someone (their offer, answer or ICE candidate). */
  async handleSignal(from: PeerId, data: SignalData) {
    // An offer from someone new means they're calling us: open a line.
    const line = this.lines.get(from) ?? this.open(from)
    const { pc } = line

    if ('sdp' in data) {
      await pc.setRemoteDescription(data.sdp)
      if (data.sdp.type === 'offer') {
        await pc.setLocalDescription(await pc.createAnswer())
        this.sendSignal(from, { sdp: pc.localDescription!.toJSON() })
      }
      // Now candidates can be used: add the ones that came too early.
      for (const c of line.early.splice(0)) await pc.addIceCandidate(c)
    } else if (pc.remoteDescription) {
      await pc.addIceCandidate(data.candidate)
    } else {
      line.early.push(data.candidate)
    }
  }

  /** Someone left: close their line. */
  hangUp(id: PeerId) {
    const line = this.lines.get(id)
    if (!line) return
    line.pc.close()
    line.audio.srcObject = null
    this.lines.delete(id)
  }

  /** Muting just stops sending sound; the lines stay open. */
  setMuted(muted: boolean) {
    for (const track of this.mic?.getAudioTracks() ?? []) track.enabled = !muted
  }

  /** Leaving: close every line and turn the mic off (the browser's mic light goes out). */
  close() {
    for (const id of [...this.lines.keys()]) this.hangUp(id)
    for (const track of this.mic?.getTracks() ?? []) track.stop()
  }

  /** For testing: how each line is doing. */
  states(): Record<PeerId, RTCPeerConnectionState> {
    return Object.fromEntries([...this.lines].map(([id, l]) => [id, l.pc.connectionState]))
  }

  /** Make a new line to `id`. */
  private open(id: PeerId): Line {
    const pc = new RTCPeerConnection({ iceServers: this.iceServers })
    const audio = new Audio()
    audio.autoplay = true
    const line: Line = { pc, audio, early: [] }
    this.lines.set(id, line)

    // Send our mic down this line. With no mic, still ask to *receive* audio.
    if (this.mic) {
      for (const track of this.mic.getAudioTracks()) pc.addTrack(track, this.mic)
    } else {
      pc.addTransceiver('audio', { direction: 'recvonly' })
    }

    // The browser finds possible addresses for us one by one: pass each on.
    pc.onicecandidate = (e) => {
      if (e.candidate) this.sendSignal(id, { candidate: e.candidate.toJSON() })
    }

    // Their audio arrives: play it.
    pc.ontrack = (e) => {
      const stream = e.streams[0] ?? new MediaStream([e.track])
      audio.srcObject = stream
      void audio.play().catch(() => {}) // can be refused until the user taps the page
      this.onAudio(id, stream)
    }

    return line
  }
}
