import Home from './pages/Home'

/** Top-level component. Later it will switch between the home page and a room. */
export default function App() {
  // Not connected to the server yet; the next step wires these up.
  // (The PIN is deliberately never logged.)
  return (
    <Home
      onCreate={() => console.log('create room')}
      onJoin={(code) => console.log('join room', code)}
    />
  )
}
