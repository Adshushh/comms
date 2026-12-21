import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
// Self-hosted font files (no request to Google Fonts).
import '@fontsource/archivo-black'
import './index.css'
import App from './App.tsx'

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
  </StrictMode>,
)
