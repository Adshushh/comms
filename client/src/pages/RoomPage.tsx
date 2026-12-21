import BackButton from '../components/BackButton'
import type { Room } from '../lib/room'
import styles from './RoomPage.module.css'

type Props = {
  room: Room
  myName: string
  /** Colours of the half you came from (see index.css). */
  scheme: 'light' | 'dark'
  onLeave: () => void
}

/**
 * Temporary room screen: code, PIN (host only) and who's here.
 * The real design (avatars, speaking ring, controls) replaces this later.
 */
export default function RoomPage({ room, myName, scheme, onLeave }: Props) {
  const iAmHost = room.myId === room.hostId
  const people = [
    { id: room.myId, name: `${myName} (YOU)` },
    ...room.peers.map((p) => ({ id: p.id, name: p.name })),
  ]

  return (
    <main className={`${styles.room} ${scheme}`}>
      <BackButton onClick={onLeave} />
      <header className={styles.header}>
        <span className={styles.code}>{room.code}</span>
        {iAmHost && room.pin && <span className={styles.pin}>PIN {room.pin}</span>}
      </header>

      <ul className={styles.people}>
        {people.map((p) => (
          <li key={p.id}>
            {p.name}
            {p.id === room.hostId && <span className={styles.tag}>HOST</span>}
          </li>
        ))}
      </ul>

      <button className={styles.leave} onClick={onLeave}>
        LEAVE
      </button>
    </main>
  )
}
