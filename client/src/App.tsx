import { useCallback, useEffect, useRef, useState } from 'react'
import { openConnection, type Connection } from './lib/connection'
import { canPickSpeaker, getMic, listDevices, type Devices } from './lib/mic'
import { cleanName, saveName } from './lib/name'
import { ERROR_TEXT, type ClientMsg, type IceServer, type PeerId, type ServerMsg } from './lib/protocol'
import { updateRoom, type Room } from './lib/room'
import { loadSettings, saveSettings, type Settings } from './lib/settings'
import { SpeakingDetector } from './lib/speaking'
import { Voice, type SignalData } from './lib/voice'
import Home from './pages/Home'
import RoomPage from './pages/RoomPage'
import SettingsPanel from './pages/SettingsPanel'

/** Top-level component: owns the server connection and shows home or room. */
export default function App() {
  const [room, setRoom] = useState<Room | null>(null)
  // The room keeps the colours of the half you came from:
  // CREATE (off-white) → "light", JOIN (black) → "dark".
  const [scheme, setScheme] = useState<'light' | 'dark'>('dark')
  const [myName, setMyName] = useState('')
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  // useRef holds a value that isn't drawn on screen, so changing it doesn't
  // re-render. Good for the connection object itself.
  const conn = useRef<Connection | null>(null)
  // Whether we've made it into a room on this connection. A ref, not state,
  // because the message handler needs the current value right away.
  const inRoom = useRef(false)
  // Voice: the audio lines to everyone, and who's talking.
  const voice = useRef<Voice | null>(null)
  const detector = useRef<SpeakingDetector | null>(null)
  // Setup messages that arrive while we're still waiting for the mic.
  const early = useRef<{ from: PeerId; data: SignalData }[]>([])
  const [speaking, setSpeaking] = useState<ReadonlySet<PeerId>>(new Set())
  // How loud each person is for you, in % (missing = 100).
  const [volumes, setVolumes] = useState<Record<PeerId, number>>({})
  // The gear menu's settings (remembered in this browser), plus what it lists.
  const [settings, setSettings] = useState(loadSettings)
  const [devices, setDevices] = useState<Devices>({ inputs: [], outputs: [] })
  const [hasMic, setHasMic] = useState(false)
  // True once the mic and Voice are set up (so the mute effect below re-runs then).
  const [voiceReady, setVoiceReady] = useState(false)
  // Push-to-talk: is the key (or the mic button) held down right now?
  const [talking, setTalking] = useState(false)
  const myIdRef = useRef<PeerId | null>(null)
  // How loud our own mic is right now, for the level bar. useCallback keeps
  // it the same function between renders, so the bar's animation doesn't restart.
  const micLevel = useCallback(() => {
    const id = myIdRef.current
    return id === null ? 0 : (detector.current?.level(id) ?? 0)
  }, [])

  // Keep the mic/speaker lists fresh when a headset is plugged in or out.
  useEffect(() => {
    const refresh = () => void listDevices().then(setDevices)
    navigator.mediaDevices.addEventListener('devicechange', refresh)
    return () => navigator.mediaDevices.removeEventListener('devicechange', refresh)
  }, [])

  // Whether the mic actually sends. Muted always wins (also when the host
  // muted us); with push-to-talk on, it only sends while the key is held.
  const myMuted = room?.myMuted ?? true
  const micOff = myMuted || (settings.pushToTalk && !talking)
  useEffect(() => {
    voice.current?.setMuted(micOff)
  }, [micOff, voiceReady])

  // Push-to-talk key: held = talking. Only while in a room with it turned on.
  const inARoom = room !== null
  useEffect(() => {
    if (!inARoom || !settings.pushToTalk) return
    const key = settings.pttKey
    const down = (e: KeyboardEvent) => {
      if (e.code !== key) return
      e.preventDefault() // e.g. Space shouldn't also press a focused button
      if (!e.repeat) setTalking(true)
    }
    const up = (e: KeyboardEvent) => {
      if (e.code !== key) return
      e.preventDefault()
      setTalking(false)
    }
    // Switching to another window while holding the key: stop talking.
    const stop = () => setTalking(false)
    window.addEventListener('keydown', down)
    window.addEventListener('keyup', up)
    window.addEventListener('blur', stop)
    return () => {
      window.removeEventListener('keydown', down)
      window.removeEventListener('keyup', up)
      window.removeEventListener('blur', stop)
      setTalking(false)
    }
  }, [inARoom, settings.pushToTalk, settings.pttKey])

  /** Back to the home page, closing the connection, with an optional message. */
  function goHome(message = '') {
    voice.current?.close() // hangs up and turns the mic off
    voice.current = null
    setVoiceReady(false)
    detector.current?.close()
    detector.current = null
    early.current = []
    setSpeaking(new Set())
    setVolumes({})
    conn.current?.close()
    conn.current = null
    inRoom.current = false
    setRoom(null)
    setBusy(false)
    setError(message)
  }

  /**
   * Once the server has let us in: ask for the mic (only now, so a wrong PIN
   * never shows the popup), then call everyone already in the room.
   */
  async function startVoice(myId: PeerId, iceServers: IceServer[], callIds: PeerId[]) {
    // Read straight from storage: this runs inside an older closure, so the
    // `settings` state here could be out of date.
    const saved = loadSettings()
    const mic = await getMic(saved.inputId)
    if (!inRoom.current) {
      // Left while the mic popup was open.
      for (const t of mic?.getTracks() ?? []) t.stop()
      return
    }
    if (!mic) {
      // No mic, or permission refused: stay in and listen, shown as muted.
      conn.current?.send({ type: 'mute', muted: true })
      setRoom((r) => r && { ...r, myMuted: true })
    }

    setHasMic(!!mic)
    myIdRef.current = myId
    void listDevices().then(setDevices) // names are visible now that we have permission

    const speakingNow = new SpeakingDetector(setSpeaking)
    detector.current = speakingNow
    voice.current = new Voice(
      mic,
      iceServers,
      (to, data) => conn.current?.send({ type: 'signal', to, data }),
      (id, stream) => speakingNow.add(id, stream),
    )
    voice.current.setMicVolume(saved.micVolume)
    if (saved.outputId) voice.current.setOutput(saved.outputId).catch(() => {})
    // Watch what we actually send (after the mic volume), for our own name and the level bar.
    if (voice.current.outgoing) speakingNow.add(myId, voice.current.outgoing)
    if (import.meta.env.DEV) Object.assign(window, { commsVoice: voice.current }) // for testing
    setVoiceReady(true) // the effect above now sets the mic on/off

    for (const { from, data } of early.current.splice(0)) handleSignal(from, data)
    for (const id of callIds) voice.current.call(id).catch((e) => console.warn('call failed', e))
  }

  function handleSignal(from: PeerId, data: SignalData) {
    if (!voice.current) {
      early.current.push({ from, data }) // still waiting for the mic
      return
    }
    voice.current.handleSignal(from, data).catch((e) => console.warn('signal failed', e))
  }

  function handleMessage(msg: ServerMsg) {
    switch (msg.type) {
      case 'created':
        inRoom.current = true
        setScheme(loadSettings().theme ?? 'light')
        setRoom({
          code: msg.code,
          myId: msg.id,
          hostId: msg.id,
          pin: msg.pin,
          peers: [],
          myMuted: false,
          locked: false,
        })
        setBusy(false)
        void startVoice(msg.id, msg.iceServers, []) // nobody to call yet
        break
      case 'joined':
        inRoom.current = true
        setScheme(loadSettings().theme ?? 'dark')
        setRoom({
          code: msg.code,
          myId: msg.id,
          hostId: msg.hostId,
          pin: null,
          peers: msg.peers,
          myMuted: false,
          locked: false, // you can only join an unlocked room
        })
        setBusy(false)
        // We're the newcomer, so we call everyone already here.
        void startVoice(
          msg.id,
          msg.iceServers,
          msg.peers.map((p) => p.id),
        )
        break
      case 'signal':
        handleSignal(msg.from, msg.data as SignalData)
        break
      case 'error':
        // Errors during create/join send you back to try again. (Once in a
        // room, errors only come from host actions; those come later.)
        if (!inRoom.current) goHome(ERROR_TEXT[msg.error])
        break
      case 'kicked':
        goHome('You were removed from the room')
        break
      default:
        if (msg.type === 'peer-left') {
          voice.current?.hangUp(msg.id)
          detector.current?.remove(msg.id)
        }
        // Everything else updates the room. `setRoom(fn)` gives us the latest
        // room even if several messages arrive back to back.
        setRoom((current) => current && updateRoom(current, msg))
    }
  }

  /** Connect to the server and send the first message (create or join). */
  async function start(first: ClientMsg & { name: string }) {
    saveName(first.name) // remembered for next time
    setMyName(cleanName(first.name))
    setBusy(true)
    setError('')
    try {
      conn.current = await openConnection(handleMessage, () =>
        goHome('Connection lost'),
      )
      conn.current.send(first)
    } catch {
      goHome("Can't reach the server")
    }
  }

  /** A change from the gear menu: remember it and apply it straight away. */
  function changeSettings(change: Partial<Settings>) {
    const next = { ...settings, ...change }
    setSettings(next)
    saveSettings(next)
    if (change.micVolume !== undefined) voice.current?.setMicVolume(change.micVolume)
    if (change.inputId !== undefined) void voice.current?.setInput(change.inputId)
    if (change.outputId !== undefined) voice.current?.setOutput(change.outputId).catch(() => {})
    if (change.theme) setScheme(change.theme)
  }

  if (room) {
    return (
      <RoomPage
        room={room}
        myName={myName}
        scheme={scheme}
        speaking={speaking}
        volumes={volumes}
        settingsPanel={
          <SettingsPanel
            settings={settings}
            scheme={scheme}
            devices={devices}
            hasMic={hasMic}
            canPickSpeaker={canPickSpeaker}
            micLevel={micLevel}
            onChange={changeSettings}
          />
        }
        onVolume={(id, percent) => {
          voice.current?.setVolume(id, percent)
          setVolumes((v) => ({ ...v, [id]: percent }))
        }}
        // Host actions: the server checks they really come from the host.
        onForceMute={(id) => conn.current?.send({ type: 'force-mute', id })}
        onKick={(id) => conn.current?.send({ type: 'kick', id })}
        onNewPin={() => conn.current?.send({ type: 'reset-pin' })}
        onLock={(locked) => conn.current?.send({ type: 'lock', locked })}
        pushToTalk={settings.pushToTalk ? settings.pttKey : null}
        talking={talking}
        onTalk={setTalking}
        onToggleMute={() => {
          const muted = !room.myMuted
          conn.current?.send({ type: 'mute', muted }) // the server tells everyone else
          setRoom({ ...room, myMuted: muted })
        }}
        onLeave={() => {
          conn.current?.send({ type: 'leave' })
          goHome()
        }}
      />
    )
  }

  return (
    <Home
      busy={busy}
      error={error}
      onClearError={() => setError('')}
      onCreate={(name) => start({ type: 'create', name })}
      onJoin={(code, pin, name) => start({ type: 'join', code, pin, name })}
    />
  )
}
