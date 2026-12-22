import { getMic } from './mic'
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
  /** Keeps their audio flowing (muted: the sound itself comes out of `gain`). */
  audio: HTMLAudioElement
  /** Their volume knob, once their audio has arrived. */
  gain: GainNode | null
  /** ICE candidates that arrived before their offer/answer: used once it's in. */
  early: RTCIceCandidateInit[]
}

export class Voice {
  private lines = new Map<PeerId, Line>()
  /** Plays everyone's audio, each through their own volume knob. */
  private ctx = new AudioContext()
  /** Volume per person, 0–2 (1 = normal). Kept even before their audio arrives. */
  private volumes = new Map<PeerId, number>()
  /** Browsers keep audio paused until the page is tapped: un-pause on any tap. */
  private wake = () => void this.ctx.resume()
  /** Our mic, or null if we couldn't get one (listen-only). */
  private mic: MediaStream | null
  /**
   * The mic goes mic → knob (micGain) → `sending`, and `sending` is what
   * everyone receives. Swapping mics only changes the start of that chain,
   * so the lines to other people never need touching.
   */
  private micSource: MediaStreamAudioSourceNode | null = null
  private micGain: GainNode
  private sending: MediaStream | null = null
  private muted = false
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
    this.micGain = this.ctx.createGain()
    if (mic) {
      const out = this.ctx.createMediaStreamDestination()
      this.micGain.connect(out)
      this.sending = out.stream
      this.plugIn(mic)
    }
    this.iceServers = iceServers
    this.sendSignal = sendSignal
    this.onAudio = onAudio
    this.wake()
    document.addEventListener('pointerdown', this.wake)
  }

  /** What we send (the mic after its volume knob), or null with no mic. */
  get outgoing(): MediaStream | null {
    return this.sending
  }

  /** How loud your mic is sent: 0–200 (%). */
  setMicVolume(percent: number) {
    this.micGain.gain.value = Math.max(0, Math.min(200, percent)) / 100
  }

  /** Switch to another microphone. Returns false if it can't be opened. */
  async setInput(deviceId: string): Promise<boolean> {
    if (!this.mic) return false // never had mic permission: nothing to swap
    const next = await getMic(deviceId)
    if (!next) return false
    for (const track of this.mic.getTracks()) track.stop()
    this.mic = next
    this.plugIn(next)
    return true
  }

  /** Play everyone through another speaker or headset (where the browser allows it). */
  async setOutput(deviceId: string) {
    const ctx = this.ctx as AudioContext & { setSinkId?: (id: string) => Promise<void> }
    await ctx.setSinkId?.(deviceId)
  }

  /** How loud someone is for you: 0–200 (%). Only changes what you hear. */
  setVolume(id: PeerId, percent: number) {
    const v = Math.max(0, Math.min(200, percent)) / 100
    this.volumes.set(id, v)
    const gain = this.lines.get(id)?.gain
    if (gain) gain.gain.value = v
  }

  /** We're the newcomer: call someone already in the room. */
  async call(id: PeerId) {
    const { pc } = this.open(id)
    await pc.setLocalDescription(await pc.createOffer())
    this.sendSignal(id, { sdp: pc.localDescription!.toJSON() })
  }

  /** A setup message from someone (their offer, answer or ICE candidate). */
  async handleSignal(from: PeerId, data: SignalData) {
    // A fresh offer from someone we already had a line with means they
    // reconnected (or moved tabs): their old line is dead, start over.
    const isOffer = 'sdp' in data && data.sdp.type === 'offer'
    if (isOffer && this.lines.get(from)?.pc.remoteDescription) this.hangUp(from, true)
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

  /** Someone left: close their line. `keepVolume` when it's about to be re-made. */
  hangUp(id: PeerId, keepVolume = false) {
    const line = this.lines.get(id)
    if (!line) return
    line.pc.close()
    line.gain?.disconnect()
    line.audio.srcObject = null
    this.lines.delete(id)
    if (!keepVolume) this.volumes.delete(id)
  }

  /**
   * We got back into the room after a dropped connection. `peerIds` is who's
   * there now. Lines still connected are kept (audio goes peer to peer, so it
   * may never have stopped); the rest are called again, as a newcomer would.
   */
  rejoined(peerIds: PeerId[], iceServers: IceServer[]) {
    this.iceServers = iceServers
    for (const id of [...this.lines.keys()]) {
      if (!peerIds.includes(id)) this.hangUp(id) // left while we were away
    }
    for (const id of peerIds) {
      if (this.lines.get(id)?.pc.connectionState === 'connected') continue
      this.hangUp(id, true)
      this.call(id).catch((e) => console.warn('call failed', e))
    }
  }

  /** Muting just stops sending sound; the lines stay open. */
  setMuted(muted: boolean) {
    this.muted = muted
    for (const track of this.mic?.getAudioTracks() ?? []) track.enabled = !muted
  }

  /** Leaving: close every line and turn the mic off (the browser's mic light goes out). */
  close() {
    for (const id of [...this.lines.keys()]) this.hangUp(id)
    for (const track of this.mic?.getTracks() ?? []) track.stop()
    document.removeEventListener('pointerdown', this.wake)
    void this.ctx.close()
  }

  /** For testing: how each line is doing. */
  states(): Record<PeerId, RTCPeerConnectionState> {
    return Object.fromEntries([...this.lines].map(([id, l]) => [id, l.pc.connectionState]))
  }

  /** Connect a mic to the start of the sending chain (replacing any old one). */
  private plugIn(mic: MediaStream) {
    for (const track of mic.getAudioTracks()) track.enabled = !this.muted
    this.micSource?.disconnect()
    this.micSource = this.ctx.createMediaStreamSource(mic)
    this.micSource.connect(this.micGain)
  }

  /** Make a new line to `id`. */
  private open(id: PeerId): Line {
    // Testing switch: localStorage 'squack:relay' = '1' sends everything
    // through the TURN relay, never directly (later: a "hide my IP" setting).
    const relayOnly = localStorage.getItem('squack:relay') === '1'
    const pc = new RTCPeerConnection({
      iceServers: this.iceServers,
      iceTransportPolicy: relayOnly ? 'relay' : 'all',
    })
    const audio = new Audio()
    audio.autoplay = true
    audio.muted = true
    const line: Line = { pc, audio, gain: null, early: [] }
    this.lines.set(id, line)

    // Send our mic down this line. With no mic, still ask to *receive* audio.
    if (this.sending) {
      for (const track of this.sending.getAudioTracks()) pc.addTrack(track, this.sending)
    } else {
      pc.addTransceiver('audio', { direction: 'recvonly' })
    }

    // The browser finds possible addresses for us one by one: pass each on.
    pc.onicecandidate = (e) => {
      if (e.candidate) this.sendSignal(id, { candidate: e.candidate.toJSON() })
    }

    // Their audio arrives: play it through their volume knob.
    // (Chrome only delivers WebRTC audio to Web Audio while it's also
    // attached to an <audio> element, hence the muted one.)
    pc.ontrack = (e) => {
      const stream = e.streams[0] ?? new MediaStream([e.track])
      audio.srcObject = stream
      void audio.play().catch(() => {})
      line.gain?.disconnect()
      line.gain = this.ctx.createGain()
      line.gain.gain.value = this.volumes.get(id) ?? 1
      this.ctx.createMediaStreamSource(stream).connect(line.gain).connect(this.ctx.destination)
      this.onAudio(id, stream)
    }

    return line
  }
}
