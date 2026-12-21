//! Comms signaling server.
//!
//! Step 1a: a minimal WebSocket echo server. It accepts connections on
//! `/ws` and sends every text message straight back. Room logic comes next.

use axum::{
    Router,
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    response::Response,
    routing::get,
};
use std::net::SocketAddr;

// `#[tokio::main]` turns `main` into an async function by starting the tokio
// runtime (an event loop + thread pool), similar to `asyncio.run(main())`.
#[tokio::main]
async fn main() {
    // Logging: prints `tracing::info!` etc. to stderr.
    tracing_subscriber::fmt::init();

    // A Router maps URL paths to handler functions (like Flask routes).
    let app = Router::new().route("/ws", get(ws_handler));

    let addr = SocketAddr::from(([127, 0, 0, 1], 8080));
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("failed to bind port 8080");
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
                if socket.send(Message::Text(text)).await.is_err() {
                    break; // client went away mid-send
                }
            }
            Message::Close(_) => break,
            // Ping/Pong are answered automatically; we ignore binary for now.
            _ => {}
        }
    }

    tracing::info!("client disconnected");
}
