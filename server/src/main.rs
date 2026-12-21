//! Comms signaling server.
//!
//! Accepts WebSocket connections on `/ws`, parses each message, and keeps
//! rooms in memory. This file is the networking; the room rules live in
//! `rooms.rs`.

mod protocol;
mod rooms;

use axum::{
    Router,
    extract::State,
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    response::Response,
    routing::get,
};
use protocol::{ClientMsg, ErrorCode, PeerId, ServerMsg};
use rooms::{AppState, Outbox, clean_name, normalize_code, valid_pin};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::mpsc;

// `#[tokio::main]` turns `main` into an async function by starting the tokio
// runtime (an event loop + thread pool), similar to `asyncio.run(main())`.
#[tokio::main]
async fn main() {
    // Logging: prints `tracing::info!` etc. to stderr.
    tracing_subscriber::fmt::init();

    // The shared state. `Arc` = "atomically reference counted": a pointer
    // that many tasks can hold at once. Every connection gets a cheap copy of
    // the pointer, and they all see the same rooms.
    let state = Arc::new(AppState::default());

    // A Router maps URL paths to handler functions (like Flask routes).
    // `.with_state` makes `state` available to every handler.
    let app = Router::new()
        .route("/ws", get(ws_handler))
        .with_state(state);

    // Port comes from the PORT env var, defaulting to 8080.
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(8080);
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .unwrap_or_else(|e| panic!("failed to bind {addr}: {e}"));
    tracing::info!("listening on ws://{addr}/ws");

    axum::serve(listener, app).await.expect("server error");
}

/// Runs on an HTTP GET to `/ws`. A WebSocket starts life as a normal HTTP
/// request with an "Upgrade" header; `WebSocketUpgrade` completes that
/// handshake and then hands us the open socket in `handle_socket`.
async fn ws_handler(State(state): State<Arc<AppState>>, ws: WebSocketUpgrade) -> Response {
    // `move |socket| ...` is a closure (like a Python lambda) that takes
    // ownership of `state` so the new task can keep using it.
    ws.on_upgrade(move |socket| handle_socket(socket, state))
}

/// How many messages can wait in one connection's outbox.
const OUTBOX_SIZE: usize = 64;

/// What we know about one connection.
struct Conn {
    id: PeerId,
    /// The room this connection is in, if any.
    /// `Option` is Rust's version of "a value or None".
    room: Option<String>,
    /// A copy of our own outbox sender, handed to the room on create/join so
    /// other connections can message us.
    outbox: Outbox,
}

/// One of these runs per connected client, as its own lightweight tokio
/// "task" (a green thread). Thousands can run on a handful of OS threads,
/// because each one yields at every `.await` while it waits for the network.
async fn handle_socket(mut socket: WebSocket, state: Arc<AppState>) {
    // `outbox` is the sending end (given to rooms), `inbox` the receiving end
    // (only this task reads it).
    let (outbox, mut inbox) = mpsc::channel::<ServerMsg>(OUTBOX_SIZE);
    let mut conn = Conn { id: state.new_peer_id(), room: None, outbox };
    tracing::info!(id = conn.id, "client connected");

    loop {
        // Wait for whichever happens first: a message from the browser, or a
        // message from another connection landing in our outbox.
        tokio::select! {
            incoming = socket.recv() => {
                // `None` or an error means the client is gone.
                let Some(Ok(msg)) = incoming else { break };
                match msg {
                    Message::Text(text) => {
                        if let Some(reply) = handle_text(&state, &mut conn, &text)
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
            Some(msg) = inbox.recv() => {
                // Kicked: the room already removed us; forget it here too.
                // The connection stays open so they could join another room.
                if matches!(msg, ServerMsg::Kicked) {
                    conn.room = None;
                }
                if send(&mut socket, &msg).await.is_err() {
                    break;
                }
            }
        }
    }

    // However the loop ended, take this person out of their room.
    if let Some(code) = conn.room.take() {
        state.leave(&code, conn.id);
    }
    tracing::info!(id = conn.id, "client disconnected");
}

/// Decide what to do with one text message. Returns the reply to send back
/// to this client, if there is one. Plain (non-async) code: all the rules
/// live here and in `rooms.rs`, away from the networking.
fn handle_text(state: &AppState, conn: &mut Conn, text: &str) -> Option<ServerMsg> {
    let msg = match serde_json::from_str::<ClientMsg>(text) {
        Ok(msg) => msg,
        Err(e) => {
            tracing::debug!(id = conn.id, "bad message: {e}");
            return error(ErrorCode::BadRequest);
        }
    };

    match msg {
        ClientMsg::Create { name } => {
            if conn.room.is_some() {
                return error(ErrorCode::BadRequest); // already in a room
            }
            let (code, pin) = state.create_room(conn.id, clean_name(&name), conn.outbox.clone());
            tracing::info!(id = conn.id, %code, "room created");
            conn.room = Some(code.clone());
            Some(ServerMsg::Created { code, pin, id: conn.id })
        }

        ClientMsg::Join { code, pin, name } => {
            if conn.room.is_some() {
                return error(ErrorCode::BadRequest);
            }
            let Some(code) = normalize_code(&code) else {
                return error(ErrorCode::BadRequest);
            };
            if !valid_pin(&pin) {
                return error(ErrorCode::BadRequest);
            }
            match state.join(&code, &pin, conn.id, clean_name(&name), conn.outbox.clone()) {
                Ok(reply) => {
                    tracing::info!(id = conn.id, %code, "joined room");
                    conn.room = Some(code);
                    Some(reply)
                }
                Err(e) => error(e),
            }
        }

        ClientMsg::Leave => {
            // The connection stays open, so they can create or join again.
            if let Some(code) = conn.room.take() {
                state.leave(&code, conn.id);
            }
            None
        }

        ClientMsg::Signal { to, data } => {
            let Some(code) = &conn.room else {
                return error(ErrorCode::BadRequest);
            };
            state.relay(code, conn.id, to, data);
            None
        }

        ClientMsg::Mute { muted } => {
            let Some(code) = &conn.room else {
                return error(ErrorCode::BadRequest);
            };
            state.set_muted(code, conn.id, muted);
            None
        }

        ClientMsg::Kick { id } => {
            let Some(code) = &conn.room else {
                return error(ErrorCode::BadRequest);
            };
            match state.kick(code, conn.id, id) {
                Ok(()) => {
                    tracing::info!(id = conn.id, kicked = id, "kicked");
                    None
                }
                Err(e) => error(e),
            }
        }

        ClientMsg::ResetPin => {
            let Some(code) = &conn.room else {
                return error(ErrorCode::BadRequest);
            };
            match state.reset_pin(code, conn.id) {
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
async fn send(socket: &mut WebSocket, msg: &ServerMsg) -> Result<(), axum::Error> {
    let json = serde_json::to_string(msg).expect("ServerMsg always serializes");
    socket.send(Message::Text(json.into())).await
}
