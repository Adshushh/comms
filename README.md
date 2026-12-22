# Squack

Instant voice rooms in the browser. Type a 5-letter code and a 4-digit PIN and you're talking.
No accounts, no install. Live at squack.gg (soon).

Work in progress.

## Layout

- `server/` – signaling server (Rust, tokio + axum)
- `client/` – web app (React + Vite + TypeScript), coming soon

## Running the server

Needs Rust (via [rustup](https://rustup.rs)) and Node 22+ for the end-to-end tests.

```bash
cd server
cargo run                                      # ws://127.0.0.1:8080/ws (set PORT to change)
cargo test                                     # unit tests
cargo build && node --test scripts/signaling.test.mjs   # end-to-end tests
```
