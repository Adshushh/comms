import { useCallback, useEffect, useRef, useState } from 'react'
import { retryPause, openConnection, type Connection } from './lib/connection'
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

/** Top-level component: owns the server connection and shows home or room. */
export default function App() {
  const [room, setRoom] = useState<Room | null>(null)
  // The room keeps the colours of the half you came from:
  // CREATE (off-white) → "light", JOIN (black) → "dark".
  const [scheme, setScheme] = useState<'light' | 'dark'>('dark')
  const [myName, setMyName] = useState('')
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  // A join that's waiting on "already in this room in another tab?".
  const [clash, setClash] = useState<JoinMsg | null>(null)
  // The room whose host has to let us in, while we wait for the answer.
  const [waitingFor, setWaitingFor] = useState<string | null>(null)
  const askedFor = useRef('')
  // Opened from an invite link? Used once: after you've been in the room,
  // going home shows the normal CREATE / JOIN page.
  const [invite, setInvite] = useState(INVITE)
  // Reloaded while in a room: this tab's seat, to take straight back (see
  // lib/resume.ts). Read once; an invite link in the address bar wins.
  const [resume, setResume] = useState(() => (INVITE ? null : loadSeat()))
  // useRef holds a value that isn't drawn on screen, so changing it doesn't
  // re-render. Good for the connection object itself.
  const conn = useRef<Connection | null>(null)
  // Whether we've made it into a room on this connection. A ref, not state,
  // because the message handler needs the current value right away.
  const inRoom = useRef(false)
  // Goes up each time voice starts or stops. startVoice waits for the mic
  // popup; if this changed meanwhile, that mic belongs to a room we've left.
  const voiceRun = useRef(0)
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
  const [canHideIp, setCanHideIp] = useState(true)
  const [devices, setDevices] = useState<Devices>({ inputs: [], outputs: [] })
  const [hasMic, setHasMic] = useState(false)
  // True once the mic and Voice are set up (so the mute effect below re-runs then).
  const [voiceReady, setVoiceReady] = useState(false)
  // Push-to-talk: is the key (or the mic button) held down right now?
  const [talking, setTalking] = useState(false)
  const myIdRef = useRef<PeerId | null>(null)
  // Our seat: the room code, our rejoin ticket, and our name. Used to get
  // back in after a dropped connection, or to hand the seat to another tab.
  const seat = useRef<{ code: string; ticket: string } | null>(null)
  const myNameRef = useRef('')
  // Connection dropped, trying to get back in (shown in the room).
  const [reconnecting, setReconnecting] = useState(false)
  const rejoining = useRef(false)
  // How loud our own mic is right now, for the level bar. useCallback keeps
  // it the same function between renders, so the bar's animation doesn't restart.
  const micLevel = useCallback(() => {
    const id = myIdRef.current
    return id === null ? 0 : (detector.current?.level(id) ?? 0)
  }, [])

  // Remember our seat in this tab, so a reload can take it back.
  useEffect(() => {
    const s = seat.current
    if (room && s) saveSeat({ ...s, name: myNameRef.current, scheme })
  }, [room, scheme])

  // After a reload: rejoin with the saved ticket (no PIN, same name and host
  // role). A ref guard, because React runs mount effects twice in dev.
  const resumeStarted = useRef(false)
  useEffect(() => {
    if (!resume || resumeStarted.current) return
    resumeStarted.current = true
    void (async () => {
      // Another tab already in that room (e.g. a duplicated tab, which copies
      // sessionStorage): don't take its seat behind its back.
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
    // Runs once, at start-up.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  // Keep the mic/speaker lists fresh when a headset is plugged in or out.
  useEffect(() => {
    // No mediaDevices on plain-http pages (browsers hide the mic API there).
    const media = navigator.mediaDevices
    if (!media) return
    const refresh = () => void listDevices().then(setDevices)
    media.addEventListener('devicechange', refresh)
    return () => media.removeEventListener('devicechange', refresh)
  }, [])

  // Whether the mic actually sends. Muted always wins (also when the host
  // muted us); with push-to-talk on, it only sends while the key is held.
  const myMuted = room?.myMuted ?? true
  const micOff = myMuted || (settings.pushToTalk && !talking)
  useEffect(() => {
    voice.current?.setMuted(micOff)
  }, [micOff, voiceReady])

  // Push-to-talk: holding the key (or the mic button) is a clear "I want to
  // talk", so if you're muted (by yourself or the host) it unmutes you first.
  // With no mic there's nothing to send, so it stays a no-op.
  // Refs, so the key listener below always sees the latest values.
  const mutedRef = useRef(myMuted)
  const hasMicRef = useRef(hasMic)
  useEffect(() => {
    mutedRef.current = myMuted
    hasMicRef.current = hasMic
  }, [myMuted, hasMic])
  const talk = useCallback((on: boolean) => {
    if (on && mutedRef.current && hasMicRef.current) {
      mutedRef.current = false
      conn.current?.send({ type: 'mute', muted: false }) // the server tells everyone else
      setRoom((r) => r && { ...r, myMuted: false })
    }
    setTalking(on)
  }, [])

  // Push-to-talk key: held = talking. Only while in a room with it turned on.
  const inARoom = room !== null
  useEffect(() => {
    if (!inARoom || !settings.pushToTalk) return
    const key = settings.pttKey
    const down = (e: KeyboardEvent) => {
      if (e.code !== key) return
      e.preventDefault() // e.g. Space shouldn't also press a focused button
      if (!e.repeat) talk(true)
    }
    const up = (e: KeyboardEvent) => {
      if (e.code !== key) return
      e.preventDefault()
      talk(false)
    }
    // Switching to another window while holding the key: stop talking.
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

  /** Back to the home page, closing the connection, with an optional message. */
  function goHome(message = '') {
    voiceRun.current++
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

  /**
   * Once the server has let us in: ask for the mic (only now, so a wrong PIN
   * never shows the popup), then call everyone already in the room.
   */
  async function startVoice(myId: PeerId, iceServers: IceServer[], callIds: PeerId[]) {
    // Read straight from storage: this runs inside an older closure, so the
    // `settings` state here could be out of date.
    const saved = loadSettings()
    const run = ++voiceRun.current
    const mic = await getMic(saved.inputId)
    if (run !== voiceRun.current) {
      // Left (or left and entered another room) while the mic popup was open.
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
      myId,
      mic,
      iceServers,
      saved.hideIp,
      (to, data) => conn.current?.send({ type: 'signal', to, data }),
      (id, stream) => speakingNow.add(id, stream),
    )
    voice.current.setMicVolume(saved.micVolume)
    if (saved.outputId) voice.current.setOutput(saved.outputId).catch(() => {})
    // Watch what we actually send (after the mic volume), for our own name and the level bar.
    if (voice.current.outgoing) speakingNow.add(myId, voice.current.outgoing)
    if (import.meta.env.DEV) Object.assign(window, { squackVoice: voice.current }) // for testing
    setCanHideIp(voice.current.canHideIp)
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

  /** Remember our seat, and tell the other tabs we're in this room. */
  function claimRoom(code: string, ticket: string) {
    seat.current = { code, ticket }
    setInvite(null)
    setTabRoom(code, { ticket, name: myNameRef.current })
  }

  /** The connection dropped. In a room: try to get back in. Otherwise: home. */
  function lost() {
    conn.current = null
    console.info('squack: connection to the server dropped at', new Date().toLocaleTimeString())
    if (inRoom.current && seat.current) void reconnect(seat.current)
    else goHome('Connection lost')
  }

  /**
   * Keep trying to reconnect, then rejoin with our ticket. The server holds
   * our seat for 60 s and is the one who says when it's gone (an error reply).
   * Voice lines go peer to peer, so they may keep working the whole time.
   *
   * Counts attempts rather than watching the clock: Chrome may run timers in
   * a background tab only once a minute, and a clock-based limit would then
   * give up after a single real try. Showing the tab again, or the network
   * coming back, cuts the wait short (retryPause).
   */
  async function reconnect(mySeat: { code: string; ticket: string }) {
    rejoining.current = true
    setReconnecting(true)
    // 40 tries, 1.5 s apart = 60 s in a tab that isn't throttled.
    for (let attempt = 0; attempt < 40 && inRoom.current; attempt++) {
      try {
        const c = await openConnection(handleMessage, lost)
        if (!inRoom.current) return c.close() // left meanwhile
        conn.current = c
        c.send({ type: 'rejoin', code: mySeat.code, ticket: mySeat.ticket })
        return // the reply ("joined" or an error) arrives as a message
      } catch {
        await retryPause(1500) // server unreachable: wait, retry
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
          ask: loadSettings().askToJoin, // what we asked for in `create`
          knocks: [],
        })
        setBusy(false)
        void startVoice(msg.id, msg.iceServers, []) // nobody to call yet
        break
      case 'joined':
        inRoom.current = true
        claimRoom(msg.code, msg.ticket)
        if (voice.current) {
          // Back after a dropped connection: same seat, voice already running.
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
                knocks: [], // if we're host, the server sends them again
                myMuted: msg.muted,
              },
          )
          const ids = msg.peers.map((p) => p.id)
          voice.current.rejoined(ids, msg.iceServers)
          break
        }
        // After a reload we came in through rejoin: keep the room's colours.
        if (resume) setScheme(resume.scheme)
        else setScheme(loadSettings().theme ?? 'dark')
        rejoining.current = false
        setReconnecting(false) // dropped while the mic popup was still open
        setResume(null)
        setRoom({
          code: msg.code,
          myId: msg.id,
          hostId: msg.hostId,
          pin: null, // the host gets it in a pin-reset (only after a rejoin)
          peers: msg.peers,
          myMuted: msg.muted,
          locked: msg.locked,
          ask: msg.ask,
          knocks: [],
        })
        setWaitingFor(null)
        setBusy(false)
        // We're the newcomer, so we call everyone already here.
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
        // Errors during create/join send you back to try again. (Once in a
        // room, errors only come from host actions; those come later.)
        // Rejoining and told "slow down" (busy shared network): that isn't
        // "your seat is gone", so wait a moment and try again.
        if (rejoining.current && inRoom.current && msg.error === 'RATE_LIMITED' && seat.current) {
          const mySeat = seat.current
          conn.current?.close()
          conn.current = null
          rejoining.current = false
          void retryPause(3000).then(() => {
            if (inRoom.current) void reconnect(mySeat)
          })
        }
        // Couldn't rejoin (away too long, so the seat is gone).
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
        if (msg.type === 'peer-left') {
          voice.current?.hangUp(msg.id)
          detector.current?.remove(msg.id)
        }
        if (msg.type === 'knock') voice.current?.knock()
        // Everything else updates the room. `setRoom(fn)` gives us the latest
        // room even if several messages arrive back to back.
        setRoom((current) => current && updateRoom(current, msg))
    }
  }

  /** GO was pressed: create, or join (after checking other tabs). */
  async function start(first: ClientMsg & { name: string }) {
    saveName(first.name) // remembered for next time
    setMyName(cleanName(first.name))
    myNameRef.current = cleanName(first.name)
    setBusy(true)
    setError('')
    if (first.type === 'join' && (await inRoomElsewhere(first.code.toUpperCase()))) {
      setBusy(false)
      setClash(first) // ask: use it here, or cancel?
      return
    }
    void connect(first)
  }

  /**
   * "Use here": take the other tab's seat with its ticket (the server then
   * sends that tab home). If it has gone meanwhile, just join normally.
   */
  async function moveHere(first: JoinMsg) {
    setClash(null)
    setBusy(true)
    const code = first.code.toUpperCase()
    const theirs = await takeSeat(code)
    if (!theirs) return void connect(first)
    setMyName(theirs.name) // the seat keeps its name
    myNameRef.current = theirs.name
    void connect({ type: 'rejoin', code, ticket: theirs.ticket })
  }

  /** Connect to the server and send the first message (create or join). */
  async function connect(first: ClientMsg) {
    if (first.type === 'join') askedFor.current = first.code.toUpperCase()
    try {
      conn.current = await openConnection(handleMessage, lost)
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
            // Host only: others don't get to choose.
            ask={room.hostId === room.myId ? room.ask : null}
            onAsk={(ask) => {
              conn.current?.send({ type: 'set-ask', ask })
              changeSettings({ askToJoin: ask }) // the same for your next room
            }}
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
        onAnswerKnock={(id, allow) => conn.current?.send({ type: 'answer-knock', id, allow })}
        pushToTalk={settings.pushToTalk ? settings.pttKey : null}
        talking={talking}
        reconnecting={reconnecting}
        onTalk={talk}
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

  // Getting back into the room after a reload: a blank moment, not a flash
  // of the home page.
  if (resume) return null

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
      {/* Shown over the join form, so CANCEL leaves the form as it was. */}
      {clash && (
        <TabClash
          code={clash.code.toUpperCase()}
          onUseHere={() => moveHere(clash)}
          onCancel={() => setClash(null)}
          // Local testing only: two tabs in one room is how voice gets tested.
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
