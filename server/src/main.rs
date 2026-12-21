//! Comms signaling server.
//!
//! Step 1b: accepts WebSocket connections on `/ws` and parses each message
//! as a protocol message. Invalid messages get a `BAD_REQUEST` error back.
//! Room logic comes next.

mod protocol;

use axum::{
    Router,
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    response::Response,
    routing::get,
};
use protocol::{ClientMsg, ErrorCode, ServerMsg};
use std::net::SocketAddr;

// `#[tokio::main]` turns `main` into an async function by starting the tokio
// runtime (an event loop + thread pool), similar to `asyncio.run(main())`.
#[tokio::main]
async fn main() {
    // Logging: prints `tracing::info!` etc. to stderr.
    tracing_subscriber::fmt::init();

    // A Router maps URL paths to handler functions (like Flask routes).
    let app = Router::new().route("/ws", get(ws_handler));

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
async fn ws_handler(ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(handle_socket)
}

/// One of these runs per connected client, as its own lightweight tokio
/// "task" (a green thread). Thousands can run on a handful of OS threads,
/// because each one yields at every `.await` while it waits for the network.
async fn handle_socket(mut socket: WebSocket) {
    tracing::info!("client connected");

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
                match serde_json::from_str::<ClientMsg>(&text) {
                    Ok(parsed) => {
                        // Safe to log: `Pin`'s Debug output is redacted.
                        tracing::info!("got {parsed:?}");
                    }
                    Err(e) => {
                        tracing::debug!("bad message: {e}");
                        let reply = ServerMsg::Error { error: ErrorCode::BadRequest };
                        if send(&mut socket, &reply).await.is_err() {
                            break; // client went away mid-send
                        }
                    }
                }
            }
            Message::Close(_) => break,
            // Ping/Pong are answered automatically; we ignore binary for now.
            _ => {}
        }
    }

    tracing::info!("client disconnected");
}

/// Serialize a server message to JSON and send it as a text frame.
async fn send(socket: &mut WebSocket, msg: &ServerMsg) -> Result<(), axum::Error> {
    let json = serde_json::to_string(msg).expect("ServerMsg always serializes");
    socket.send(Message::Text(json.into())).await
}
