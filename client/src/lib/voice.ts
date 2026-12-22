import { getMic } from './mic'
import type { IceServer, PeerId } from './protocol'
import { readStored } from './storage'

/**
 * The voice "mesh": one RTCPeerConnection (a direct audio line) to every
 * other person in the room. The server only passes the setup messages along;
 * the audio itself goes browser to browser.
 *
 * Setting up a line is a handshake, sent through the server as `signal`s:
 *   1. caller   → offer   ("here's the audio I can send and receive")
 *   2. answerer → answer  ("agreed, here's mine")
 *   3. both     → ICE candidates ("try reaching me at this address")
 * The newcomer calls everyone already in the room; people already there only
 * answer. After a dropped connection, though, two people can end up calling
 * each other at the same moment ("glare"). Then the lower id's call wins: the
 * other side gives up its own call and answers. See `handleSignal`.
 */

/** What travels inside a `signal` message. */
export type SignalData = ({ sdp: RTCSessionDescriptionInit } | { candidate: RTCIceCandidateInit }) & {
  /**
   * Which call this belongs to: picked by the caller, repeated in the answer
   * and candidates. Leftovers from an abandoned call are then easy to ignore.
   */
  call?: string
}

/** Call again this long after a line failed... */
const REDIAL_FAILED_MS = 1000
/** ...or went quiet. Short dropouts heal by themselves, so give those a chance. */
const REDIAL_QUIET_MS = 5000

type Line = {
  pc: RTCPeerConnection
  /** The call this line was made for (see SignalData). */
  call: string | undefined
  /** We called, and they haven't answered yet. */
  calling: boolean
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
  /** Counts mic switches, so only the latest one takes effect. */
  private micSwitch = 0
  private closed = false
  private myId: PeerId
  private iceServers: IceServer[]
  /** Sends a `signal` to one person through the server. */
  private sendSignal: (to: PeerId, data: SignalData) => void
  /** Called with each person's audio as it starts, e.g. to watch who's talking. */
  private onAudio: (id: PeerId, stream: MediaStream) => void

  constructor(
    myId: PeerId,
    mic: MediaStream | null,
    iceServers: IceServer[],
    sendSignal: (to: PeerId, data: SignalData) => void,
    onAudio: (id: PeerId, stream: MediaStream) => void,
  ) {
    this.myId = myId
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
    const thisSwitch = ++this.micSwitch
    const next = await getMic(deviceId)
    if (!next) return false
    if (this.closed || thisSwitch !== this.micSwitch) {
      // We left, or picked yet another mic, while this one was opening.
      for (const track of next.getTracks()) track.stop()
      return false
    }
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

  /** Call someone (dropping any line we already had with them). */
  async call(id: PeerId) {
    this.hangUp(id, true)
    const line = this.open(id, newCallId(), true)
    const { pc, call } = line
    const offer = await pc.createOffer()
    // They called us meanwhile and won, or they left: this line is gone.
    if (this.lines.get(id) !== line) return
    await pc.setLocalDescription(offer)
    if (this.lines.get(id) !== line) return
    this.sendSignal(id, { sdp: pc.localDescription!.toJSON(), call })
  }

  /** A setup message from someone (their offer, answer or ICE candidate). */
  async handleSignal(from: PeerId, data: SignalData) {
    let line = this.lines.get(from)

    if ('sdp' in data && data.sdp.type === 'offer') {
      if (line && data.call && line.call === data.call) return // the same offer again
      if (line?.calling && this.myId < from) {
        // Glare, and our call wins. Send our offer again, in case they never
        // got it (they may have been reloading), and ignore theirs.
        const mine = line.pc.localDescription
        if (mine) this.sendSignal(from, { sdp: mine.toJSON(), call: line.call })
        return
      }
      // Someone new, or someone we had a line with whose end is gone (they
      // reloaded or reconnected), or glare that they win: start over and answer.
      this.hangUp(from, true)
      line = this.open(from, data.call, false)
      const { pc } = line
      await pc.setRemoteDescription(data.sdp)
      await pc.setLocalDescription(await pc.createAnswer())
      this.sendSignal(from, { sdp: pc.localDescription!.toJSON(), call: data.call })
      await this.addEarly(line)
      return
    }

    // An answer or a candidate for a call that's over: ignore it.
    if (!line || (data.call && data.call !== line.call)) return
    if ('sdp' in data) {
      if (!line.calling) return // already answered
      line.calling = false
      await line.pc.setRemoteDescription(data.sdp)
      await this.addEarly(line)
    } else if (line.pc.remoteDescription) {
      await line.pc.addIceCandidate(data.candidate)
    } else {
      line.early.push(data.candidate)
    }
  }

  /** Use the candidates that arrived before the offer/answer did. */
  private async addEarly(line: Line) {
    for (const c of line.early.splice(0)) await line.pc.addIceCandidate(c)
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
    this.closed = true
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
  private open(id: PeerId, call: string | undefined, calling: boolean): Line {
    // Testing switch: localStorage 'squack:relay' = '1' sends everything
    // through the TURN relay, never directly (later: a "hide my IP" setting).
    const relayOnly = readStored('squack:relay') === '1'
    const pc = new RTCPeerConnection({
      iceServers: this.iceServers,
      iceTransportPolicy: relayOnly ? 'relay' : 'all',
    })
    const audio = new Audio()
    audio.autoplay = true
    audio.muted = true
    const line: Line = { pc, call, calling, audio, gain: null, early: [] }
    this.lines.set(id, line)

    // Send our mic down this line. With no mic, still ask to *receive* audio.
    if (this.sending) {
      for (const track of this.sending.getAudioTracks()) pc.addTrack(track, this.sending)
    } else {
      pc.addTransceiver('audio', { direction: 'recvonly' })
    }

    // The browser finds possible addresses for us one by one: pass each on.
    pc.onicecandidate = (e) => {
      if (e.candidate) this.sendSignal(id, { candidate: e.candidate.toJSON(), call })
    }

    // The line went dead (e.g. they moved from Wi-Fi to mobile data, so their
    // address changed): call again. "failed" is the browser giving up, which
    // can take half a minute, so don't wait for it if a "disconnected" line
    // stays that way. Both ends may redial at once; that's glare, which
    // handleSignal sorts out.
    pc.onconnectionstatechange = () => {
      const state = pc.connectionState
      if (state !== 'failed' && state !== 'disconnected') return
      const redial = () => {
        if (this.lines.get(id) !== line) return // left, or already re-made
        if (pc.connectionState !== state) return // healed, or "failed" has its own timer
        this.call(id).catch((e) => console.warn('call failed', e))
      }
      setTimeout(redial, state === 'failed' ? REDIAL_FAILED_MS : REDIAL_QUIET_MS)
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

/** Random, so two calls never share an id. */
function newCallId(): string {
  return Math.random().toString(36).slice(2)
}
