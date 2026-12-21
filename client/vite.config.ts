import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'

// https://vite.dev/config/
export default defineConfig({
  plugins: [react()],
  server: {
    // Fixed port, away from Vite's default 5173 so it doesn't clash with other projects.
    // strictPort: fail loudly instead of silently picking another port.
    port: 5180,
    strictPort: true,
    // The page connects to its own address at /ws. In development Vite passes
    // that on to the Rust signaling server; in production Caddy will do the same.
    proxy: {
      '/ws': { target: 'ws://127.0.0.1:8080', ws: true },
    },
  },
})
