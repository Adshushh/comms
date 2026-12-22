//! Squack signaling server.
//!
//! Accepts WebSocket connections on `/ws`, parses each message, and keeps
//! rooms in memory. This file is the networking; the room rules live in
//! `rooms.rs`.

mod cloudflare;
mod limits;
mod protocol;
mod proxy;
mod rooms;
mod security;
mod turn;

use axum::{
    Router,
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    extract::{ConnectInfo, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use limits::{ConnLimit, ConnSlot, LOBBY_TIMEOUT, MessageBudget};
use protocol::{ClientMsg, ErrorCode, PeerId, ServerMsg};
use rooms::{Outbox, Rooms, clean_name, ice_servers, normalize_code, valid_pin};
use security::Guard;
use serde_json::value::to_raw_value;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// Everything the server remembers. One copy, shared by all connections.
#[derive(Default)]
struct App {
    rooms: Rooms,
    guard: Guard,
    /// Open connections per IP (an `Arc` so each connection's slot can
    /// hand itself back when it closes).
    conns: Arc<ConnLimit>,
    /// Read the client IP from `X-Forwarded-For` (only behind Caddy).
    trust_proxy: bool,
}

// `#[tokio::main]` turns `main` into an async function by starting the tokio
// runtime (an event loop + thread pool), similar to `asyncio.run(main())`.
#[tokio::main]
async fn main() {
    // Logging: prints `tracing::info!` etc. to stderr.
    tracing_subscriber::fmt::init();

    // The shared state. `Arc` = "atomically reference counted": a pointer
    // that many tasks can hold at once. Every connection gets a cheap copy of
    // the pointer, and they all see the same rooms.
    if turn::init() {
        tracing::info!("TURN on: browsers get our own STUN/TURN server");
    } else {
        tracing::info!("TURN off (no TURN_SECRET/TURN_HOST): public STUN only");
    }
    if cloudflare::start() {
        tracing::info!("asking Cloudflare for relay logins");
    }
    let trust_proxy = proxy::trust_proxy_from_env();
    if trust_proxy {
        tracing::info!("TRUST_PROXY on: client IPs come from X-Forwarded-For");
    }
    let app = Arc::new(App {
        trust_proxy,
        ..App::default()
    });

    // Background task: once a minute, forget old lockout/rate-limit entries.
    // `tokio::spawn` starts a task that runs alongside everything else.
    let pruner = app.clone();
    tokio::spawn(async move {
        let mut every_minute = tokio::time::interval(Duration::from_secs(60));
        loop {
            every_minute.tick().await;
            pruner.guard.prune(Instant::now());
        }
    });

    // Background task: every 2s, remove people whose connection dropped and
    // who didn't rejoin within the grace period.
    let sweeper = app.clone();
    tokio::spawn(async move {
        let mut every_2s = tokio::time::interval(Duration::from_secs(2));
        loop {
            every_2s.tick().await;
            sweeper.rooms.sweep(Instant::now());
        }
    });

    // A Router maps URL paths to handler functions (like Flask routes).
    // `.with_state` makes `app` available to every handler.
    let router = Router::new().route("/ws", get(ws_handler)).with_state(app);

    // Port comes from the PORT env var, defaulting to 8080.
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(8080);
    // Which address to listen on. Default: only this machine. In Docker it's
    // set to 0.0.0.0 ("any"), so connections from outside the container get in.
    let host: IpAddr = std::env::var("BIND_ADDR")
        .ok()
        .and_then(|h| h.parse().ok())
        .unwrap_or([127, 0, 0, 1].into());
    let addr = SocketAddr::new(host, port);
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .unwrap_or_else(|e| panic!("failed to bind {addr}: {e}"));
    tracing::info!("listening on ws://{addr}/ws");

    // `with_connect_info` lets handlers see each client's IP address.
    let service = router.into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, service).await.expect("server error");
}

/// Runs on an HTTP GET to `/ws`. A WebSocket starts life as a normal HTTP
/// request with an "Upgrade" header; `WebSocketUpgrade` completes that
/// handshake and then hands us the open socket in `handle_socket`.
async fn ws_handler(
    State(app): State<Arc<App>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    // Only pages on our own site may connect (see `proxy::same_origin`).
    if !proxy::same_origin(&headers) {
        tracing::warn!("websocket from another site refused");
        return (StatusCode::FORBIDDEN, "wrong origin").into_response();
    }
    // Behind Caddy, `addr` is Caddy's IP; the real one is in a header.
    let ip = proxy::client_ip(addr.ip(), &headers, app.trust_proxy);
    // Too many connections open from this IP already: refuse before the
    // WebSocket even starts (HTTP 429 "Too Many Requests").
    let Some(slot) = app.conns.try_open(ip) else {
        tracing::warn!(%ip, "too many connections");
        return (StatusCode::TOO_MANY_REQUESTS, "too many connections").into_response();
    };
    // `move |socket| ...` is a closure (like a Python lambda) that takes
    // ownership of `app` and `ip` so the new task can keep using them.
    // Refuse oversized messages: SDP offers are a few KB, so 16 KB is plenty.
    ws.max_message_size(MAX_MESSAGE_BYTES)
        .max_frame_size(MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| handle_socket(socket, app, ip, slot))
}

/// How many messages can wait in one connection's outbox.
const OUTBOX_SIZE: usize = 64;
/// With OUTBOX_SIZE, this caps what one connection can hold at 1 MB.
const MAX_MESSAGE_BYTES: usize = 16 * 1024;
/// A client that takes longer than this to accept a message has stopped
/// reading. Drop it, or everything sent to it would sit in our memory. (If
/// it was only a bad network, the browser reconnects and rejoins.)
const SEND_TIMEOUT: Duration = Duration::from_secs(10);
/// Heartbeat: ping every 15s; drop the connection after 40s of silence.
/// Browsers reply to pings with pongs automatically, so a live client is
/// never silent for long.
const PING_EVERY: Duration = Duration::from_secs(15);
const SILENCE_LIMIT: Duration = Duration::from_secs(40);

/// What we know about one connection.
struct Conn {
    id: PeerId,
    ip: IpAddr,
    /// The room this connection is in, if any.
    /// `Option` is Rust's version of "a value or None".
    room: Option<String>,
    /// The room we're waiting to be let into, if any.
    waiting: Option<String>,
    /// A copy of our own outbox sender, handed to the room on create/join so
    /// other connections can message us.
    outbox: Outbox,
    /// The receiving end of `outbox` (only this connection reads it).
    inbox: mpsc::Receiver<ServerMsg>,
}

impl Conn {
    fn new(app: &App, ip: IpAddr) -> Self {
        let (outbox, inbox) = mpsc::channel(OUTBOX_SIZE);
        Conn {
            id: app.rooms.new_peer_id(),
            ip,
            room: None,
            waiting: None,
            outbox,
            inbox,
        }
    }

    /// Called before entering a room: a fresh id and an empty outbox, so
    /// nothing from an earlier room follows us in. Otherwise a late "you were
    /// kicked" from the old room would make us forget the new one (leaving a
    /// ghost member there), and an id we had to give up (our seat moved to
    /// another connection) could end up in the same room twice.
    fn start_afresh(&mut self, app: &App) {
        *self = Conn::new(app, self.ip);
    }

    /// In a room, or waiting to be let into one.
    fn taken(&self) -> bool {
        self.room.is_some() || self.waiting.is_some()
    }
}

/// One of these runs per connected client, as its own lightweight tokio
/// "task" (a green thread). Thousands can run on a handful of OS threads,
/// because each one yields at every `.await` while it waits for the network.
async fn handle_socket(mut socket: WebSocket, app: Arc<App>, ip: IpAddr, _slot: ConnSlot) {
    // `_slot` is held until this function ends; dropping it frees the slot.
    let mut conn = Conn::new(&app, ip);
    tracing::info!(id = conn.id, ip = %conn.ip, "client connected");

    let mut last_heard = Instant::now();
    // Last moment this connection was in a room (or when it opened).
    let mut last_in_room = Instant::now();
    let mut budget = MessageBudget::new(Instant::now());
    let mut ping_timer =
        tokio::time::interval_at(tokio::time::Instant::now() + PING_EVERY, PING_EVERY);

    loop {
        if conn.taken() {
            last_in_room = Instant::now();
        }
        // Wait for whichever happens first: a message from the browser, or a
        // message from another connection landing in our outbox.
        tokio::select! {
            incoming = socket.recv() => {
                // `None` or an error means the client is gone.
                let Some(Ok(msg)) = incoming else { break };
                last_heard = Instant::now(); // any message, pongs included
                match msg {
                    Message::Text(text) => {
                        if !budget.take(Instant::now()) {
                            tracing::warn!(id = conn.id, "too many messages, dropping");
                            break;
                        }
                        if let Some(reply) = handle_text(&app, &mut conn, &text)
                            && send(&mut socket, &reply).await.is_err()
                        {
                            break; // client went away mid-send
                        }
                    }
                    Message::Close(_) => break,
                    // Ping/Pong are answered automatically; binary is ignored.
                    _ => {}
                }
            }
            _ = ping_timer.tick() => {
                if last_heard.elapsed() > SILENCE_LIMIT {
                    tracing::info!(id = conn.id, "no heartbeat, dropping");
                    break;
                }
                if !conn.taken() && last_in_room.elapsed() > LOBBY_TIMEOUT {
                    tracing::info!(id = conn.id, "not in a room, closing");
                    break;
                }
                if send_raw(&mut socket, Message::Ping(Default::default())).await.is_err() {
                    break;
                }
            }
            Some(msg) = conn.inbox.recv() => {
                // Kicked, or our seat moved to another connection (another
                // tab): we're no longer in the room, so forget it here too.
                // The connection stays open so they could join another room.
                if matches!(msg, ServerMsg::Kicked | ServerMsg::Replaced) {
                    conn.room = None;
                }
                // The host let us in, or we're not getting in.
                if conn.waiting.is_some() {
                    match msg {
                        ServerMsg::Joined { .. } => {
                            tracing::info!(id = conn.id, "let in");
                            conn.room = conn.waiting.take();
                        }
                        ServerMsg::Error { error } => {
                            conn.waiting = None;
                            // Counts like a wrong PIN, so someone who's been
                            // refused can't keep asking all day.
                            if error == ErrorCode::Refused {
                                app.guard.record_failure(conn.ip, Instant::now());
                            }
                        }
                        _ => {}
                    }
                }
                if send(&mut socket, &msg).await.is_err() {
                    break;
                }
            }
        }
    }

    // The connection dropped without LEAVE: keep their seat for a few
    // seconds in case it was a network blip and they rejoin.
    // (If they were waiting, the host may have let them in this very moment;
    // `disconnect` handles both.)
    if let Some(code) = conn.room.take().or(conn.waiting.take()) {
        app.rooms
            .disconnect(&code, conn.id, &conn.outbox, Instant::now());
    }
    tracing::info!(id = conn.id, "client disconnected");
}

/// Decide what to do with one text message. Returns the reply to send back
/// to this client, if there is one. Plain (non-async) code: all the rules
/// live here and in `rooms.rs`, away from the networking.
fn handle_text(app: &App, conn: &mut Conn, text: &str) -> Option<ServerMsg> {
    let msg = match serde_json::from_str::<ClientMsg>(text) {
        Ok(msg) => msg,
        Err(e) => {
            tracing::debug!(id = conn.id, "bad message: {e}");
            return error(ErrorCode::BadRequest);
        }
    };

    match msg {
        ClientMsg::Create { name, ask } => {
            if conn.taken() {
                return error(ErrorCode::BadRequest); // already in a room
            }
            let Some(name) = clean_name(&name) else {
                return error(ErrorCode::BadRequest); // username is required
            };
            if let Err(e) = app.guard.allow_attempt(conn.ip, Instant::now()) {
                return error(e);
            }
            conn.start_afresh(app);
            let (code, pin, ticket) =
                app.rooms
                    .create_room_asking(conn.id, name, conn.outbox.clone(), ask);
            tracing::info!(id = conn.id, %code, "room created");
            conn.room = Some(code.clone());
            Some(ServerMsg::Created {
                code,
                pin,
                id: conn.id,
                ice_servers: ice_servers(),
                ticket,
            })
        }

        ClientMsg::Rejoin { code, ticket } => {
            if conn.taken() {
                return error(ErrorCode::BadRequest);
            }
            let Some(code) = normalize_code(&code) else {
                return error(ErrorCode::BadRequest);
            };
            // Not gated by the join limit: other people's joins from the same
            // IP (a college) mustn't lock you out of your own seat. A ticket
            // is 128 random bits, so there's nothing to guess quickly, and the
            // per-connection message budget still stops floods.
            let now = Instant::now();
            conn.start_afresh(app);
            match app.rooms.rejoin(&code, &ticket, conn.outbox.clone()) {
                // A good ticket doesn't count toward the join limit: after a
                // Wi-Fi blip, a whole college behind one IP rejoins at once,
                // and none of them should be sent home for it.
                Ok((reply, id)) => {
                    tracing::info!(id, %code, "rejoined room");
                    conn.id = id; // we're back in our old seat
                    conn.room = Some(code);
                    Some(reply)
                }
                // A wrong one counts, like a failed join.
                Err(e) => {
                    app.guard.record_failure(conn.ip, now);
                    error(e)
                }
            }
        }

        ClientMsg::Join { code, pin, name } => {
            if conn.taken() {
                return error(ErrorCode::BadRequest);
            }
            let Some(code) = normalize_code(&code) else {
                return error(ErrorCode::BadRequest);
            };
            if !valid_pin(&pin) {
                return error(ErrorCode::BadRequest);
            }
            let Some(name) = clean_name(&name) else {
                return error(ErrorCode::BadRequest); // username is required
            };
            let now = Instant::now();
            // Rate limit first, then lockout, and only then look at the PIN.
            let checks = app
                .guard
                .allow_attempt(conn.ip, now)
                .and_then(|()| app.guard.check_locked(conn.ip, &code, now));
            if let Err(e) = checks {
                return error(e);
            }
            conn.start_afresh(app);
            match app
                .rooms
                .join_at(&code, &pin, conn.id, name, conn.outbox.clone(), now)
            {
                Ok(ServerMsg::Waiting) => {
                    tracing::info!(id = conn.id, %code, "asking to join");
                    conn.waiting = Some(code);
                    Some(ServerMsg::Waiting)
                }
                Ok(reply) => {
                    tracing::info!(id = conn.id, %code, "joined room");
                    conn.room = Some(code);
                    Some(reply)
                }
                Err(ErrorCode::BadPin) => {
                    tracing::info!(id = conn.id, %code, "wrong PIN");
                    app.guard.record_wrong_pin(conn.ip, &code, now);
                    app.guard.record_failure(conn.ip, now);
                    error(ErrorCode::BadPin)
                }
                Err(ErrorCode::NotFound) => {
                    app.guard.record_failure(conn.ip, now);
                    error(ErrorCode::NotFound)
                }
                Err(e) => error(e),
            }
        }

        ClientMsg::Leave => {
            // The connection stays open, so they can create or join again.
            if let Some(code) = conn.room.take() {
                app.rooms.leave(&code, conn.id);
            }
            if let Some(code) = conn.waiting.take() {
                app.rooms.leave(&code, conn.id);
                // The host may have just let us in: drop that "joined".
                conn.start_afresh(app);
            }
            None
        }

        ClientMsg::Signal { to, data } => {
            let Some(code) = &conn.room else {
                return error(ErrorCode::BadRequest);
            };
            let Ok(data) = to_raw_value(&data) else {
                return error(ErrorCode::BadRequest);
            };
            app.rooms.relay(code, conn.id, to, data);
            None
        }

        ClientMsg::Mute { muted } => {
            let Some(code) = &conn.room else {
                return error(ErrorCode::BadRequest);
            };
            app.rooms.set_muted(code, conn.id, muted);
            None
        }

        ClientMsg::Kick { id } => {
            let Some(code) = &conn.room else {
                return error(ErrorCode::BadRequest);
            };
            match app.rooms.kick(code, conn.id, id) {
                // The room got a new PIN; tell the host what it is.
                Ok(pin) => {
                    tracing::info!(id = conn.id, kicked = id, "kicked");
                    Some(ServerMsg::PinReset { pin })
                }
                Err(e) => error(e),
            }
        }

        ClientMsg::ForceMute { id } => {
            let Some(code) = &conn.room else {
                return error(ErrorCode::BadRequest);
            };
            match app.rooms.force_mute(code, conn.id, id) {
                Ok(()) => None,
                Err(e) => error(e),
            }
        }

        ClientMsg::Lock { locked } => {
            let Some(code) = &conn.room else {
                return error(ErrorCode::BadRequest);
            };
            match app.rooms.set_locked(code, conn.id, locked) {
                Ok(()) => None,
                Err(e) => error(e),
            }
        }

        ClientMsg::SetAsk { ask } => {
            let Some(code) = &conn.room else {
                return error(ErrorCode::BadRequest);
            };
            match app.rooms.set_ask(code, conn.id, ask) {
                Ok(()) => None,
                Err(e) => error(e),
            }
        }

        ClientMsg::AnswerKnock { id, allow } => {
            let Some(code) = &conn.room else {
                return error(ErrorCode::BadRequest);
            };
            match app.rooms.answer_knock(code, conn.id, id, allow) {
                Ok(()) => None,
                Err(e) => error(e),
            }
        }

        ClientMsg::ResetPin => {
            let Some(code) = &conn.room else {
                return error(ErrorCode::BadRequest);
            };
            match app.rooms.reset_pin(code, conn.id) {
                Ok(pin) => Some(ServerMsg::PinReset { pin }),
                Err(e) => error(e),
            }
        }
    }
}

fn error(error: ErrorCode) -> Option<ServerMsg> {
    Some(ServerMsg::Error { error })
}

/// Serialize a server message to JSON and send it as a text frame.
/// `Err` means the client is gone or has stopped reading: drop it.
async fn send(socket: &mut WebSocket, msg: &ServerMsg) -> Result<(), ()> {
    let json = serde_json::to_string(msg).expect("ServerMsg always serializes");
    send_raw(socket, Message::Text(json.into())).await
}

async fn send_raw(socket: &mut WebSocket, msg: Message) -> Result<(), ()> {
    match tokio::time::timeout(SEND_TIMEOUT, socket.send(msg)).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(_)) => Err(()), // disconnected
        Err(_) => {
            tracing::info!("client stopped reading, dropping");
            Err(())
        }
    }
}
