import type { RnnoiseWorkletNode } from '@sapphi-red/web-noise-suppressor'
import workletUrl from '@sapphi-red/web-noise-suppressor/rnnoiseWorklet.js?url'
import { loadDenoiser } from './denoise'
import { getMic } from './mic'
import type { IceServer, PeerId } from './protocol'
import { tuneForVoice } from './sdp'
import { withoutMyIp } from './hideip'
import { Volume } from './volume'

// one connection to every other person. the server only passes setup messages.
//
// new person calls everyone already inside. after a drop two people can call
// each other at the same time, then the lower id wins and the other one answers

export type SignalData = ({ sdp: RTCSessionDescriptionInit } | { candidate: RTCIceCandidateInit }) & {
  // id of the call, so leftovers from an old call can be ignored
  call?: string
}

const REDIAL_FAILED_MS = 1000
// short drops usually fix themselves so wait a bit
const REDIAL_QUIET_MS = 5000

// opus bitrate. actual use is about double because of the backup copies.
// don't use setParameters for this, it counts overhead and 32k turned into 18k.
// relay allows 16 KB/s per stream (max-bps in turnserver.conf)
const SMALL_ROOM_BITRATE = 48_000
const BIG_ROOM_BITRATE = 32_000
const SMALL_ROOM_LINES = 3

type Line = {
  pc: RTCPeerConnection
  call: string | undefined
  // we called, no answer yet
  calling: boolean
  // muted, the sound comes out of volume
  audio: HTMLAudioElement
  volume: Volume | null
  // candidates that came before the offer/answer
  early: RTCIceCandidateInit[]
}

export class Voice {
  private lines = new Map<PeerId, Line>()
  private ctx = new AudioContext()
  // 0-2, kept even before their audio starts
  private volumes = new Map<PeerId, number>()
  // browsers pause audio until you tap
  private wake = () => void this.ctx.resume()
  // null = listen only
  private mic: MediaStream | null
  // mic -> denoiser -> micVolume -> sending. changing the mic doesn't touch the connections
  private micSource: MediaStreamAudioSourceNode | null = null
  // null = the browser removes noise instead
  private denoiser: ArrayBuffer | null
  private denoiserNode: RnnoiseWorkletNode | null = null
  private micVolume: Volume
  private sending: MediaStream | null = null
  private muted = false
  // so only the last mic switch counts
  private micSwitch = 0
  private noiseSwitch = 0
  private closed = false
  // null = not chosen
  private hideIp: boolean | null
  private myId: PeerId
  private iceServers: IceServer[]
  private sendSignal: (to: PeerId, data: SignalData) => void
  private onAudio: (id: PeerId, stream: MediaStream) => void

  constructor(
    myId: PeerId,
    mic: MediaStream | null,
    denoiser: ArrayBuffer | null,
    iceServers: IceServer[],
    hideIp: boolean | null,
    sendSignal: (to: PeerId, data: SignalData) => void,
    onAudio: (id: PeerId, stream: MediaStream) => void,
  ) {
    this.myId = myId
    this.mic = mic
    this.denoiser = denoiser
    const out = this.ctx.createMediaStreamDestination()
    out.channelCount = 1 // mono
    this.micVolume = new Volume(this.ctx, out)
    if (mic) {
      this.sending = out.stream
      void this.plugIn(mic)
    }
    this.iceServers = iceServers
    this.hideIp = hideIp
    this.sendSignal = (to, data) => {
      const safe = this.hidden ? withoutMyIp(data) : data
      if (safe) sendSignal(to, safe)
    }
    this.onAudio = onAudio
    this.wake()
    document.addEventListener('pointerdown', this.wake)
  }

  get outgoing(): MediaStream | null {
    return this.sending
  }

  // these sounds only play for you
  knock() {
    this.beep(0, 320, 140, 0.12)
    this.beep(0.16, 320, 140, 0.12)
  }

  joinSound() {
    this.beep(0, 440, 440, 0.12, 0.12)
    this.beep(0.1, 660, 660, 0.18, 0.12)
  }

  leaveSound() {
    this.beep(0, 660, 660, 0.12, 0.12)
    this.beep(0.1, 440, 440, 0.18, 0.12)
  }

  private beep(delay: number, from: number, to: number, length: number, volume = 0.25) {
    const at = this.ctx.currentTime + delay
    const tone = this.ctx.createOscillator()
    const fade = this.ctx.createGain()
    tone.frequency.setValueAtTime(from, at)
    tone.frequency.exponentialRampToValueAtTime(to, at + length * 0.75)
    fade.gain.setValueAtTime(volume, at)
    fade.gain.exponentialRampToValueAtTime(0.001, at + length)
    tone.connect(fade).connect(this.ctx.destination)
    tone.start(at)
    tone.stop(at + length + 0.01)
  }

  setMicVolume(percent: number) {
    this.micVolume.set(Math.max(0, Math.min(200, percent)) / 100)
  }

  async setInput(deviceId: string): Promise<boolean> {
    if (!this.mic) return false // no permission
    const thisSwitch = ++this.micSwitch
    const next = await getMic(deviceId, !this.denoiser)
    if (!next) return false
    if (this.closed || thisSwitch !== this.micSwitch) {
      // left or switched again while this was opening
      for (const track of next.getTracks()) track.stop()
      return false
    }
    for (const track of this.mic.getTracks()) track.stop()
    this.mic = next
    void this.plugIn(next)
    return true
  }

  // the browser's noise removal can't change on an open mic, so reopen it
  async setStrongNoise(strong: boolean, deviceId: string) {
    const thisSwitch = ++this.noiseSwitch
    const denoiser = strong ? await loadDenoiser() : null
    if (thisSwitch !== this.noiseSwitch) return
    if (this.closed || !this.mic || !denoiser === !this.denoiser) return
    this.denoiser = denoiser
    // close it first or chrome may keep the old settings
    for (const track of this.mic.getTracks()) track.stop()
    await this.setInput(deviceId)
  }

  async setOutput(deviceId: string) {
    const ctx = this.ctx as AudioContext & { setSinkId?: (id: string) => Promise<void> }
    await ctx.setSinkId?.(deviceId)
  }

  setVolume(id: PeerId, percent: number) {
    const v = Math.max(0, Math.min(200, percent)) / 100
    this.volumes.set(id, v)
    this.lines.get(id)?.volume?.set(v)
  }

  // false when running locally without coturn
  get canHideIp(): boolean {
    return this.iceServers.some((s) => s.urls.some((url) => /^turns?:/.test(url)))
  }

  // on by default if there's a relay. if they turned it on themselves and there's
  // no relay, don't connect at all instead of leaking the ip
  private get hidden(): boolean {
    return this.hideIp ?? this.canHideIp
  }

  // reconnects everyone so the sound cuts for a second
  setHideIp(hide: boolean) {
    const before = this.hidden
    this.hideIp = hide
    if (this.hidden === before) return
    for (const id of [...this.lines.keys()]) {
      this.call(id).catch((e) => console.warn('call failed', e))
    }
  }

  async call(id: PeerId) {
    this.hangUp(id, true)
    const line = this.open(id, newCallId(), true)
    const { pc, call } = line
    preferBackupCopies(pc)
    const offer = await pc.createOffer()
    // they won or left
    if (this.lines.get(id) !== line) return
    await pc.setLocalDescription(offer)
    if (this.lines.get(id) !== line) return
    this.sendSignal(id, { sdp: pc.localDescription!.toJSON(), call })
  }

  async handleSignal(from: PeerId, data: SignalData) {
    let line = this.lines.get(from)

    if ('sdp' in data && data.sdp.type === 'offer') {
      if (line && data.call && line.call === data.call) return // same offer again
      if (line?.calling && this.myId < from) {
        // both called and we win. send ours again in case they missed it
        const mine = line.pc.localDescription
        if (mine) this.sendSignal(from, { sdp: mine.toJSON(), call: line.call })
        return
      }
      // new person, or they reconnected, or they won. start over and answer
      this.hangUp(from, true)
      line = this.open(from, data.call, false)
      const { pc } = line
      await pc.setRemoteDescription(this.tuned(data.sdp))
      preferBackupCopies(pc)
      await pc.setLocalDescription(await pc.createAnswer())
      this.sendSignal(from, { sdp: pc.localDescription!.toJSON(), call: data.call })
      await this.addEarly(line)
      return
    }

    // from an old call
    if (!line || (data.call && data.call !== line.call)) return
    if ('sdp' in data) {
      if (!line.calling) return // already answered
      line.calling = false
      await line.pc.setRemoteDescription(this.tuned(data.sdp))
      await this.addEarly(line)
    } else if (line.pc.remoteDescription) {
      await line.pc.addIceCandidate(data.candidate)
    } else {
      line.early.push(data.candidate)
    }
  }

  private async addEarly(line: Line) {
    for (const c of line.early.splice(0)) await line.pc.addIceCandidate(c)
  }

  hangUp(id: PeerId, keepVolume = false) {
    const line = this.lines.get(id)
    if (!line) return
    line.pc.close()
    line.volume?.disconnect()
    line.audio.srcObject = null
    this.lines.delete(id)
    if (!keepVolume) this.volumes.delete(id)
  }

  // keep lines that still work, call the rest again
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

  setMuted(muted: boolean) {
    this.muted = muted
    for (const track of this.mic?.getAudioTracks() ?? []) track.enabled = !muted
  }

  close() {
    this.closed = true
    for (const id of [...this.lines.keys()]) this.hangUp(id)
    for (const track of this.mic?.getTracks() ?? []) track.stop()
    document.removeEventListener('pointerdown', this.wake)
    void this.ctx.close()
  }

  // for testing
  states(): Record<PeerId, RTCPeerConnectionState> {
    return Object.fromEntries([...this.lines].map(([id, l]) => [id, l.pc.connectionState]))
  }

  private async plugIn(mic: MediaStream) {
    for (const track of mic.getAudioTracks()) track.enabled = !this.muted
    this.micSource?.disconnect()
    this.micSource = null
    this.denoiserNode?.disconnect()
    this.denoiserNode?.destroy()
    this.denoiserNode = null

    let node: RnnoiseWorkletNode | null = null
    if (this.denoiser) {
      try {
        // not at the top of the file, see denoise.ts
        const lib = await import('@sapphi-red/web-noise-suppressor')
        await this.ctx.audioWorklet.addModule(workletUrl)
        node = new lib.RnnoiseWorkletNode(this.ctx, { maxChannels: 1, wasmBinary: this.denoiser })
        // some mics are stereo and only the left side would get cleaned
        node.channelCount = 1
        node.channelCountMode = 'explicit'
      } catch (e) {
        console.warn('noise removal failed', e)
      }
    }
    if (this.closed || this.mic !== mic) return node?.destroy() // left or switched mic

    this.micSource = this.ctx.createMediaStreamSource(mic)
    if (node) {
      this.denoiserNode = node
      node.connect(this.micVolume.input)
    }
    this.micSource.connect(node ?? this.micVolume.input)
  }

  private tuned({ type, sdp }: RTCSessionDescriptionInit): RTCSessionDescriptionInit {
    const small = this.lines.size <= SMALL_ROOM_LINES
    return { type, sdp: sdp && tuneForVoice(sdp, small ? SMALL_ROOM_BITRATE : BIG_ROOM_BITRATE) }
  }

  private open(id: PeerId, call: string | undefined, calling: boolean): Line {
    const pc = new RTCPeerConnection({
      iceServers: this.iceServers,
      iceTransportPolicy: this.hidden ? 'relay' : 'all',
    })
    const audio = new Audio()
    audio.autoplay = true
    audio.muted = true
    const line: Line = { pc, call, calling, audio, volume: null, early: [] }
    this.lines.set(id, line)

    // no mic, still need to receive
    if (this.sending) {
      for (const track of this.sending.getAudioTracks()) pc.addTrack(track, this.sending)
    } else {
      pc.addTransceiver('audio', { direction: 'recvonly' })
    }

    pc.onicecandidate = (e) => {
      if (e.candidate) this.sendSignal(id, { candidate: e.candidate.toJSON(), call })
    }

    // "failed" can take 30s so also redial if it stays disconnected.
    // if both redial, handleSignal sorts it out
    pc.onconnectionstatechange = () => {
      const state = pc.connectionState
      if (state !== 'failed' && state !== 'disconnected') return
      const redial = () => {
        if (this.lines.get(id) !== line) return // left or already redialed
        if (pc.connectionState !== state) return // fixed itself
        this.call(id).catch((e) => console.warn('call failed', e))
      }
      setTimeout(redial, state === 'failed' ? REDIAL_FAILED_MS : REDIAL_QUIET_MS)
    }

    // chrome only gives audio to web audio if it's also on an <audio> element
    pc.ontrack = (e) => {
      const stream = e.streams[0] ?? new MediaStream([e.track])
      audio.srcObject = stream
      void audio.play().catch(() => {})
      line.volume?.disconnect()
      line.volume = new Volume(this.ctx, this.ctx.destination)
      line.volume.set(this.volumes.get(id) ?? 1)
      this.ctx.createMediaStreamSource(stream).connect(line.volume.input)
      this.onAudio(id, stream)
    }

    return line
  }
}

function newCallId(): string {
  return Math.random().toString(36).slice(2)
}

// RED: every packet also has a copy of the last one, so losing one doesn't matter.
// at 10% loss missing sound went from 6.7% to 0.6%
function preferBackupCopies(pc: RTCPeerConnection) {
  const codecs = RTCRtpReceiver.getCapabilities?.('audio')?.codecs ?? []
  const isRed = (c: { mimeType: string }) => c.mimeType.toLowerCase() === 'audio/red'
  if (!codecs.some(isRed)) return
  const redFirst = [...codecs.filter(isRed), ...codecs.filter((c) => !isRed(c))]
  try {
    for (const t of pc.getTransceivers()) t.setCodecPreferences(redFirst)
  } catch {
    // browser doesn't support it, fine
  }
}
