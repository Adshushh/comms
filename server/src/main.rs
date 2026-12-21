//! Comms signaling server.
//!
//! Accepts WebSocket connections on `/ws`, parses each message, and keeps
//! rooms in memory. So far only `create` does anything; the rest are logged.

mod protocol;
mod rooms;

use axum::{
    Router,
    extract::State,
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    response::Response,
    routing::get,
};
use protocol::{ClientMsg, ErrorCode, ServerMsg};
use rooms::{AppState, clean_name};
use std::net::SocketAddr;
use std::sync::Arc;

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

/// One of these runs per connected client, as its own lightweight tokio
/// "task" (a green thread). Thousands can run on a handful of OS threads,
/// because each one yields at every `.await` while it waits for the network.
async fn handle_socket(mut socket: WebSocket, state: Arc<AppState>) {
    // Who this connection is, and which room it's in (none yet).
    // `Option` is Rust's version of "a value or None".
    let my_id = state.new_peer_id();
    let mut my_room: Option<String> = None;
    tracing::info!(id = my_id, "client connected");

    // `recv()` returns `None` when the client disconnects, which ends the loop.
    while let Some(msg) = socket.recv().await {
        let msg = match msg {
            Ok(m) => m,
            Err(e) => {
                tracing::warn!("websocket error: {e}");
                break;
            }
        };

        match msg {
            Message::Text(text) => {
                // `from_str` returns a `Result`: `Ok(value)` or `Err(error)`.
                // Rust has no exceptions; errors are ordinary return values.
                let reply = match serde_json::from_str::<ClientMsg>(&text) {
                    // Create a room, unless this connection is already in one.
                    Ok(ClientMsg::Create { name }) if my_room.is_none() => {
                        let (code, pin) = state.create_room(my_id, clean_name(&name));
                        tracing::info!(id = my_id, %code, "room created");
                        my_room = Some(code.clone());
                        Some(ServerMsg::Created { code, pin, id: my_id })
                    }
                    Ok(ClientMsg::Create { .. }) => {
                        Some(ServerMsg::Error { error: ErrorCode::BadRequest })
                    }
                    Ok(other) => {
                        // Not implemented yet. Safe to log: PINs are redacted.
                        tracing::info!(id = my_id, "got {other:?}");
                        None
                    }
                    Err(e) => {
                        tracing::debug!("bad message: {e}");
                        Some(ServerMsg::Error { error: ErrorCode::BadRequest })
                    }
                };

                if let Some(reply) = reply
                    && send(&mut socket, &reply).await.is_err()
                {
                    break; // client went away mid-send
                }
            }
            Message::Close(_) => break,
            // Ping/Pong are answered automatically; we ignore binary for now.
            _ => {}
        }
    }

    // However the loop ended, take this person out of their room.
    if let Some(code) = my_room {
        state.leave(&code, my_id);
    }
    tracing::info!(id = my_id, "client disconnected");
}

/// Serialize a server message to JSON and send it as a text frame.
async fn send(socket: &mut WebSocket, msg: &ServerMsg) -> Result<(), axum::Error> {
    let json = serde_json::to_string(msg).expect("ServerMsg always serializes");
    socket.send(Message::Text(json.into())).await
}
