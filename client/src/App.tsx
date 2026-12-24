import { useCallback, useEffect, useRef, useState } from 'react'
import { retryPause, openConnection, type Connection } from './lib/connection'
import { loadDenoiser } from './lib/denoise'
import { keepScreenOn } from './lib/wakelock'
import { canPickSpeaker, getMic, listDevices, type Devices } from './lib/mic'
import { cleanName, saveName } from './lib/name'
import { ERROR_TEXT, type ClientMsg, type IceServer, type PeerId, type ServerMsg } from './lib/protocol'
import { updateRoom, type Room } from './lib/room'
import { loadSettings, saveSettings, type Settings } from './lib/settings'
import { SpeakingDetector } from './lib/speaking'
import { INVITE } from './lib/invite'
import { clearSeat, loadSeat, saveSeat } from './lib/resume'
import { inRoomElsewhere, setTabRoom, takeSeat } from './lib/tabs'
import { Voice, type SignalData } from './lib/voice'
import Home from './pages/Home'
import RoomPage from './pages/RoomPage'
import SettingsPanel from './pages/SettingsPanel'
import TabClash from './pages/TabClash'
import WaitingScreen from './pages/WaitingScreen'

type JoinMsg = Extract<ClientMsg, { type: 'join' }>

export default function App() {
  const [room, setRoom] = useState<Room | null>(null)
  // create = light, join = dark
  const [scheme, setScheme] = useState<'light' | 'dark'>('dark')
  const [myName, setMyName] = useState('')
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  // set when this room is already open in another tab
  const [clash, setClash] = useState<JoinMsg | null>(null)
  // waiting for the host to let us in
  const [waitingFor, setWaitingFor] = useState<string | null>(null)
  const askedFor = useRef('')
  const [invite, setInvite] = useState(INVITE)
  // seat saved before a reload. invite links win over it
  const [resume, setResume] = useState(() => (INVITE ? null : loadSeat()))
  const conn = useRef<Connection | null>(null)
  // ref because the message handler needs the latest value
  const inRoom = useRef(false)
  // goes up when voice starts or stops, so a slow mic popup can't start
  // voice in a room we already left
  const voiceRun = useRef(0)
  const voice = useRef<Voice | null>(null)
  const detector = useRef<SpeakingDetector | null>(null)
  // signals that came in before the mic was ready
  const early = useRef<{ from: PeerId; data: SignalData }[]>([])
  const [speaking, setSpeaking] = useState<ReadonlySet<PeerId>>(new Set())
  // % per person, missing = 100
  const [volumes, setVolumes] = useState<Record<PeerId, number>>({})
  const [settings, setSettings] = useState(loadSettings)
  const [canHideIp, setCanHideIp] = useState(true)
  const [devices, setDevices] = useState<Devices>({ inputs: [], outputs: [] })
  const [hasMic, setHasMic] = useState(false)
  const [voiceReady, setVoiceReady] = useState(false)
  const [talking, setTalking] = useState(false)
  const myIdRef = useRef<PeerId | null>(null)
  // used to get back in after a drop or move to another tab
  const seat = useRef<{ code: string; ticket: string } | null>(null)
  const myNameRef = useRef('')
  const [reconnecting, setReconnecting] = useState(false)
  const rejoining = useRef(false)
  // useCallback so the level bar doesn't restart every render
  const micLevel = useCallback(() => {
    const id = myIdRef.current
    return id === null ? 0 : (detector.current?.level(id) ?? 0)
  }, [])

  useEffect(() => {
    const s = seat.current
    if (room && s) saveSeat({ ...s, name: myNameRef.current, scheme })
  }, [room, scheme])

  // take the seat back after a reload. the ref is there because react runs
  // effects twice in dev
  const resumeStarted = useRef(false)
  useEffect(() => {
    if (!resume || resumeStarted.current) return
    resumeStarted.current = true
    void (async () => {
      // duplicated tabs copy sessionStorage too, so check first
      if (await inRoomElsewhere(resume.code)) {
        clearSeat()
        setResume(null)
        return
      }
      setMyName(resume.name)
      myNameRef.current = resume.name
      setScheme(resume.scheme)
      rejoining.current = true
      void connect({ type: 'rejoin', code: resume.code, ticket: resume.ticket })
    })()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  // headset plugged in or out
  useEffect(() => {
    // undefined on plain http
    const media = navigator.mediaDevices
    if (!media) return
    const refresh = () => void listDevices().then(setDevices)
    media.addEventListener('devicechange', refresh)
    return () => media.removeEventListener('devicechange', refresh)
  }, [])

  // mute always wins over push to talk
  const myMuted = room?.myMuted ?? true
  const micOff = myMuted || (settings.pushToTalk && !talking)
  useEffect(() => {
    voice.current?.setMuted(micOff)
  }, [micOff, voiceReady])

  // holding to talk also unmutes you.
  // refs so the key listener sees the latest values
  const mutedRef = useRef(myMuted)
  const hasMicRef = useRef(hasMic)
  useEffect(() => {
    mutedRef.current = myMuted
    hasMicRef.current = hasMic
  }, [myMuted, hasMic])
  const talk = useCallback((on: boolean) => {
    if (on && mutedRef.current && hasMicRef.current) {
      mutedRef.current = false
      conn.current?.send({ type: 'mute', muted: false })
      setRoom((r) => r && { ...r, myMuted: false })
    }
    setTalking(on)
  }, [])

  const inARoom = room !== null
  useEffect(() => (inARoom ? keepScreenOn() : undefined), [inARoom])
  useEffect(() => {
    if (!inARoom || !settings.pushToTalk) return
    const key = settings.pttKey
    const down = (e: KeyboardEvent) => {
      if (e.code !== key) return
      e.preventDefault() // space would press the focused button
      if (!e.repeat) talk(true)
    }
    const up = (e: KeyboardEvent) => {
      if (e.code !== key) return
      e.preventDefault()
      talk(false)
    }
    // window lost focus while holding the key
    const stop = () => talk(false)
    window.addEventListener('keydown', down)
    window.addEventListener('keyup', up)
    window.addEventListener('blur', stop)
    return () => {
      window.removeEventListener('keydown', down)
      window.removeEventListener('keyup', up)
      window.removeEventListener('blur', stop)
      setTalking(false)
    }
  }, [inARoom, settings.pushToTalk, settings.pttKey, talk])

  function goHome(message = '') {
    voiceRun.current++
    voice.current?.close()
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
    seat.current = null
    rejoining.current = false
    setReconnecting(false)
    setTabRoom(null)
    clearSeat()
    setResume(null)
    setRoom(null)
    setBusy(false)
    setWaitingFor(null)
    setError(message)
  }

  // ask for the mic only after getting in, so a wrong pin never shows the popup
  async function startVoice(myId: PeerId, iceServers: IceServer[], callIds: PeerId[]) {
    // settings state can be old in here
    const saved = loadSettings()
    const run = ++voiceRun.current
    const denoiser = saved.strongNoise ? await loadDenoiser() : null
    if (run !== voiceRun.current) return
    const mic = await getMic(saved.inputId, !denoiser)
    if (run !== voiceRun.current) {
      // left while the popup was open
      for (const t of mic?.getTracks() ?? []) t.stop()
      return
    }
    if (!mic) {
      // no mic, just listen
      conn.current?.send({ type: 'mute', muted: true })
      setRoom((r) => r && { ...r, myMuted: true })
    }

    setHasMic(!!mic)
    myIdRef.current = myId
    void listDevices().then(setDevices) // names only show up after permission

    const speakingNow = new SpeakingDetector(setSpeaking)
    detector.current = speakingNow
    voice.current = new Voice(
      myId,
      mic,
      denoiser,
      iceServers,
      saved.hideIp,
      (to, data) => conn.current?.send({ type: 'signal', to, data }),
      (id, stream) => speakingNow.add(id, stream),
    )
    voice.current.setMicVolume(saved.micVolume)
    if (saved.outputId) voice.current.setOutput(saved.outputId).catch(() => {})
    if (voice.current.outgoing) speakingNow.add(myId, voice.current.outgoing)
    if (import.meta.env.DEV) Object.assign(window, { squackVoice: voice.current }) // for testing
    setCanHideIp(voice.current.canHideIp)
    setVoiceReady(true)

    for (const { from, data } of early.current.splice(0)) handleSignal(from, data)
    for (const id of callIds) voice.current.call(id).catch((e) => console.warn('call failed', e))
  }

  function handleSignal(from: PeerId, data: SignalData) {
    if (!voice.current) {
      early.current.push({ from, data })
      return
    }
    voice.current.handleSignal(from, data).catch((e) => console.warn('signal failed', e))
  }

  function claimRoom(code: string, ticket: string) {
    seat.current = { code, ticket }
    setInvite(null)
    setTabRoom(code, { ticket, name: myNameRef.current })
  }

  function lost() {
    conn.current = null
    console.info('squack: connection to the server dropped at', new Date().toLocaleTimeString())
    if (inRoom.current && seat.current) void reconnect(seat.current)
    else goHome('Connection lost')
  }

  // server keeps our seat for 60s. count tries instead of time because chrome
  // slows down timers in background tabs
  async function reconnect(mySeat: { code: string; ticket: string }) {
    rejoining.current = true
    setReconnecting(true)
    // about 60s
    for (let attempt = 0; attempt < 40 && inRoom.current; attempt++) {
      try {
        const c = await openConnection(handleMessage, lost)
        if (!inRoom.current) return c.close() // left while connecting
        conn.current = c
        c.send({ type: 'rejoin', code: mySeat.code, ticket: mySeat.ticket })
        return
      } catch {
        await retryPause(1500)
      }
    }
    if (inRoom.current) goHome('Connection lost')
  }

  function handleMessage(msg: ServerMsg) {
    switch (msg.type) {
      case 'created':
        inRoom.current = true
        claimRoom(msg.code, msg.ticket)
        setScheme(loadSettings().theme ?? 'light')
        setRoom({
          code: msg.code,
          myId: msg.id,
          hostId: msg.id,
          pin: msg.pin,
          peers: [],
          myMuted: false,
          locked: false,
          ask: loadSettings().askToJoin,
          knocks: [],
        })
        setBusy(false)
        void startVoice(msg.id, msg.iceServers, [])
        break
      case 'joined':
        inRoom.current = true
        claimRoom(msg.code, msg.ticket)
        if (voice.current) {
          // back after a drop, voice is still running
          rejoining.current = false
          setReconnecting(false)
          setRoom(
            (r) =>
              r && {
                ...r,
                hostId: msg.hostId,
                peers: msg.peers,
                locked: msg.locked,
                ask: msg.ask,
                knocks: [], // server sends these again if we're host
                myMuted: msg.muted,
              },
          )
          const ids = msg.peers.map((p) => p.id)
          voice.current.rejoined(ids, msg.iceServers)
          break
        }
        if (resume) setScheme(resume.scheme)
        else setScheme(loadSettings().theme ?? 'dark')
        rejoining.current = false
        setReconnecting(false)
        setResume(null)
        setRoom({
          code: msg.code,
          myId: msg.id,
          hostId: msg.hostId,
          pin: null, // host gets it in pin-reset
          peers: msg.peers,
          myMuted: msg.muted,
          locked: msg.locked,
          ask: msg.ask,
          knocks: [],
        })
        setWaitingFor(null)
        setBusy(false)
        // newcomer calls everyone
        void startVoice(
          msg.id,
          msg.iceServers,
          msg.peers.map((p) => p.id),
        )
        break
      case 'waiting':
        setBusy(false)
        setWaitingFor(askedFor.current)
        break
      case 'signal':
        handleSignal(msg.from, msg.data as SignalData)
        break
      case 'error':
        // rate limited doesn't mean the seat is gone, so wait and retry
        if (rejoining.current && inRoom.current && msg.error === 'RATE_LIMITED' && seat.current) {
          const mySeat = seat.current
          conn.current?.close()
          conn.current = null
          rejoining.current = false
          void retryPause(3000).then(() => {
            if (inRoom.current) void reconnect(mySeat)
          })
        }
        // seat is gone
        else if (rejoining.current)
          goHome(inRoom.current ? 'Connection lost' : "Couldn't get back into the room")
        else if (!inRoom.current) goHome(ERROR_TEXT[msg.error])
        break
      case 'replaced':
        goHome('You opened this room in another tab')
        break
      case 'kicked':
        goHome('You were removed from the room')
        break
      default:
        if (msg.type === 'peer-joined') voice.current?.joinSound()
        if (msg.type === 'peer-left') {
          voice.current?.leaveSound()
          voice.current?.hangUp(msg.id)
          detector.current?.remove(msg.id)
        }
        if (msg.type === 'knock') voice.current?.knock()
        setRoom((current) => current && updateRoom(current, msg))
    }
  }

  async function start(first: ClientMsg & { name: string }) {
    saveName(first.name)
    setMyName(cleanName(first.name))
    myNameRef.current = cleanName(first.name)
    setBusy(true)
    setError('')
    if (first.type === 'join' && (await inRoomElsewhere(first.code.toUpperCase()))) {
      setBusy(false)
      setClash(first)
      return
    }
    void connect(first)
  }

  // take over the other tab's seat, or join normally if it's gone
  async function moveHere(first: JoinMsg) {
    setClash(null)
    setBusy(true)
    const code = first.code.toUpperCase()
    const theirs = await takeSeat(code)
    if (!theirs) return void connect(first)
    setMyName(theirs.name)
    myNameRef.current = theirs.name
    void connect({ type: 'rejoin', code, ticket: theirs.ticket })
  }

  async function connect(first: ClientMsg) {
    if (settings.strongNoise) void loadDenoiser() // so it's ready by the time we're in
    if (first.type === 'join') askedFor.current = first.code.toUpperCase()
    try {
      conn.current = await openConnection(handleMessage, lost)
      conn.current.send(first)
    } catch {
      goHome("Can't reach the server")
    }
  }

  function changeSettings(change: Partial<Settings>) {
    const next = { ...settings, ...change }
    setSettings(next)
    saveSettings(next)
    if (change.micVolume !== undefined) voice.current?.setMicVolume(change.micVolume)
    if (change.inputId !== undefined) void voice.current?.setInput(change.inputId)
    if (change.strongNoise !== undefined) {
      void voice.current?.setStrongNoise(change.strongNoise, settings.inputId)
    }
    if (change.outputId !== undefined) voice.current?.setOutput(change.outputId).catch(() => {})
    if (change.hideIp != null) voice.current?.setHideIp(change.hideIp)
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
            canHideIp={canHideIp}
            micLevel={micLevel}
            onChange={changeSettings}
            // host only
            ask={room.hostId === room.myId ? room.ask : null}
            onAsk={(ask) => {
              conn.current?.send({ type: 'set-ask', ask })
              changeSettings({ askToJoin: ask }) // remember for the next room
            }}
          />
        }
        onVolume={(id, percent) => {
          voice.current?.setVolume(id, percent)
          setVolumes((v) => ({ ...v, [id]: percent }))
        }}
        // server checks that it's really the host
        onForceMute={(id) => conn.current?.send({ type: 'force-mute', id })}
        onKick={(id) => conn.current?.send({ type: 'kick', id })}
        onNewPin={() => conn.current?.send({ type: 'reset-pin' })}
        onLock={(locked) => conn.current?.send({ type: 'lock', locked })}
        onAnswerKnock={(id, allow) => conn.current?.send({ type: 'answer-knock', id, allow })}
        pushToTalk={settings.pushToTalk ? settings.pttKey : null}
        talking={talking}
        reconnecting={reconnecting}
        onTalk={talk}
        onToggleMute={() => {
          const muted = !room.myMuted
          conn.current?.send({ type: 'mute', muted })
          setRoom({ ...room, myMuted: muted })
        }}
        onLeave={() => {
          conn.current?.send({ type: 'leave' })
          goHome()
        }}
      />
    )
  }

  // don't flash the home page while rejoining
  if (resume) return <p className="loading">LOADING…</p>

  return (
    <>
      <Home
        busy={busy}
        error={error}
        onClearError={() => setError('')}
        onCreate={(name) => start({ type: 'create', name, ask: settings.askToJoin })}
        onJoin={(code, pin, name) => start({ type: 'join', code, pin, name })}
        invite={invite}
      />
      {waitingFor && <WaitingScreen code={waitingFor} onCancel={() => goHome()} />}
      {/* on top of the form so cancel keeps what you typed */}
      {clash && (
        <TabClash
          code={clash.code.toUpperCase()}
          onUseHere={() => moveHere(clash)}
          onCancel={() => setClash(null)}
          // two tabs in one room for testing voice
          onJoinAnyway={
            import.meta.env.DEV
              ? () => {
                  setClash(null)
                  setBusy(true)
                  void connect(clash)
                }
              : undefined
          }
        />
      )}
    </>
  )
}
