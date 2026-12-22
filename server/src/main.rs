// websocket stuff. room logic is in rooms.rs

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

#[derive(Default)]
struct App {
    rooms: Rooms,
    guard: Guard,
    // open connections per ip
    conns: Arc<ConnLimit>,
    // only turn on behind caddy
    trust_proxy: bool,
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt::init();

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

    // clean up old rate limit entries
    let pruner = app.clone();
    tokio::spawn(async move {
        let mut every_minute = tokio::time::interval(Duration::from_secs(60));
        loop {
            every_minute.tick().await;
            pruner.guard.prune(Instant::now());
        }
    });

    // remove people who dropped and never came back
    let sweeper = app.clone();
    tokio::spawn(async move {
        let mut every_2s = tokio::time::interval(Duration::from_secs(2));
        loop {
            every_2s.tick().await;
            sweeper.rooms.sweep(Instant::now());
        }
    });

    let router = Router::new().route("/ws", get(ws_handler)).with_state(app);

    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(8080);
    // docker needs 0.0.0.0
    let host: IpAddr = std::env::var("BIND_ADDR")
        .ok()
        .and_then(|h| h.parse().ok())
        .unwrap_or([127, 0, 0, 1].into());
    let addr = SocketAddr::new(host, port);
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .unwrap_or_else(|e| panic!("failed to bind {addr}: {e}"));
    tracing::info!("listening on ws://{addr}/ws");

    let service = router.into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, service).await.expect("server error");
}

async fn ws_handler(
    State(app): State<Arc<App>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    if !proxy::same_origin(&headers) {
        tracing::warn!("websocket from another site refused");
        return (StatusCode::FORBIDDEN, "wrong origin").into_response();
    }
    // behind caddy addr is caddy's ip, not the user's
    let ip = proxy::client_ip(addr.ip(), &headers, app.trust_proxy);
    let Some(slot) = app.conns.try_open(ip) else {
        tracing::warn!(%ip, "too many connections");
        return (StatusCode::TOO_MANY_REQUESTS, "too many connections").into_response();
    };
    ws.max_message_size(MAX_MESSAGE_BYTES)
        .max_frame_size(MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| handle_socket(socket, app, ip, slot))
}

const OUTBOX_SIZE: usize = 64;
// sdp is only a few KB
const MAX_MESSAGE_BYTES: usize = 16 * 1024;
// if they stop reading, drop them or their messages pile up in memory
const SEND_TIMEOUT: Duration = Duration::from_secs(10);
const PING_EVERY: Duration = Duration::from_secs(15);
const SILENCE_LIMIT: Duration = Duration::from_secs(40);

struct Conn {
    id: PeerId,
    ip: IpAddr,
    room: Option<String>,
    waiting: Option<String>,
    outbox: Outbox,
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

    // new id and empty outbox before every join. without this a late "kicked"
    // from the old room could remove them from the new one
    fn start_afresh(&mut self, app: &App) {
        *self = Conn::new(app, self.ip);
    }

    fn taken(&self) -> bool {
        self.room.is_some() || self.waiting.is_some()
    }
}

async fn handle_socket(mut socket: WebSocket, app: Arc<App>, ip: IpAddr, _slot: ConnSlot) {
    let mut conn = Conn::new(&app, ip);
    tracing::info!(id = conn.id, ip = %conn.ip, "client connected");

    let mut last_heard = Instant::now();
    let mut last_in_room = Instant::now();
    let mut budget = MessageBudget::new(Instant::now());
    let mut ping_timer =
        tokio::time::interval_at(tokio::time::Instant::now() + PING_EVERY, PING_EVERY);

    loop {
        if conn.taken() {
            last_in_room = Instant::now();
        }
        tokio::select! {
            incoming = socket.recv() => {
                let Some(Ok(msg)) = incoming else { break };
                last_heard = Instant::now();
                match msg {
                    Message::Text(text) => {
                        if !budget.take(Instant::now()) {
                            tracing::warn!(id = conn.id, "too many messages, dropping");
                            break;
                        }
                        if let Some(reply) = handle_text(&app, &mut conn, &text)
                            && send(&mut socket, &reply).await.is_err()
                        {
                            break;
                        }
                    }
                    Message::Close(_) => break,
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
                // kicked or moved to another tab
                if matches!(msg, ServerMsg::Kicked | ServerMsg::Replaced) {
                    conn.room = None;
                }
                if conn.waiting.is_some() {
                    match msg {
                        ServerMsg::Joined { .. } => {
                            tracing::info!(id = conn.id, "let in");
                            conn.room = conn.waiting.take();
                        }
                        ServerMsg::Error { error } => {
                            conn.waiting = None;
                            // count it so they can't keep asking forever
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

    // dropped without leaving, keep the seat for a bit.
    // if they were waiting they might have just been let in, disconnect handles that too
    if let Some(code) = conn.room.take().or(conn.waiting.take()) {
        app.rooms
            .disconnect(&code, conn.id, &conn.outbox, Instant::now());
    }
    tracing::info!(id = conn.id, "client disconnected");
}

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
                return error(ErrorCode::BadRequest);
            }
            let Some(name) = clean_name(&name) else {
                return error(ErrorCode::BadRequest);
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
            // no join limit here, other people on the same ip shouldn't lock you out of your seat
            let now = Instant::now();
            conn.start_afresh(app);
            match app.rooms.rejoin(&code, &ticket, conn.outbox.clone()) {
                // good ticket = doesn't count towards the limit
                Ok((reply, id)) => {
                    tracing::info!(id, %code, "rejoined room");
                    conn.id = id;
                    conn.room = Some(code);
                    Some(reply)
                }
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
                return error(ErrorCode::BadRequest);
            };
            let now = Instant::now();
            // check limits before the pin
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
            if let Some(code) = conn.room.take() {
                app.rooms.leave(&code, conn.id);
            }
            if let Some(code) = conn.waiting.take() {
                app.rooms.leave(&code, conn.id);
                // in case the host let us in at the same moment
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

async fn send(socket: &mut WebSocket, msg: &ServerMsg) -> Result<(), ()> {
    let json = serde_json::to_string(msg).expect("ServerMsg always serializes");
    send_raw(socket, Message::Text(json.into())).await
}

async fn send_raw(socket: &mut WebSocket, msg: Message) -> Result<(), ()> {
    match tokio::time::timeout(SEND_TIMEOUT, socket.send(msg)).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(_)) => Err(()),
        Err(_) => {
            tracing::info!("client stopped reading, dropping");
            Err(())
        }
    }
}
