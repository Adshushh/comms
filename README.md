<a href="https://squackroom.duckdns.org">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/banner-dark.svg">
    <img src="docs/banner-light.svg" alt="SQUACK" width="100%">
  </picture>
</a>

<div align="center">

<br>

**Instant voice rooms in the browser. No account, no install.**

[![Try it live](https://img.shields.io/badge/TRY_IT_LIVE-1C1C1C?style=for-the-badge)](https://squackroom.duckdns.org)
[![CI](https://img.shields.io/github/actions/workflow/status/Adshushh/squack/ci.yml?branch=main&style=for-the-badge&label=CI&labelColor=1C1C1C&color=DAD8D1)](https://github.com/Adshushh/squack/actions/workflows/ci.yml)
![Rust](https://img.shields.io/badge/RUST-DAD8D1?style=for-the-badge&logo=rust&logoColor=1C1C1C)
![React](https://img.shields.io/badge/REACT-DAD8D1?style=for-the-badge&logo=react&logoColor=1C1C1C)
![WebRTC](https://img.shields.io/badge/WEBRTC-DAD8D1?style=for-the-badge&logo=webrtc&logoColor=1C1C1C)

<br>

<img src="docs/room.gif" alt="A room with five people. Names light up as each person speaks." width="82%">

<sub>A real room. Whoever is talking lights up, everyone else fades.</sub>

</div>

<br>

Press **CREATE ROOM** and you get a code like `KXMRP` and a PIN like `4821`. Send the link. Your friends open it, type a name, and you're all talking. When the last person leaves, the room is gone.

## The numbers

| | |
|:--|:--|
| **1.0 s** | from pressing GO to hearing audio, with your IP hidden (the default) |
| **0.6 s** | the same, on a direct connection |
| **0.6%** | of the sound goes missing when the network loses 10% of packets (it was 6.7%) |
| **5.4 MiB** | server memory with 16 people connected |
| **31 MB** | server Docker image |
| **80 KB** | JavaScript sent to the browser (gzipped) |

<details>
<summary>How these were measured</summary>
<br>

- **Join time:** median of 15 joins each way, on the live site in Mumbai. Two headless Chromium sessions with fake microphones ran on one laptop in India, timed from submitting the form until the first audio was decoded. Direct: 592 ms (544 to 3822, with one slow outlier). Relayed: 1020 ms (930 to 1301). Both ends shared a laptop, so the direct figure doesn't include internet travel time between two homes.
- **Lost sound:** two Chromium sessions through a local proxy adding 25 ms of delay, about 12 ms of jitter and 10% packet loss. The figure is the share of audio the browser had to make up. Before and after were measured the same way.
- **Memory:** resident memory of the Rust process with 16 scripted users in rooms. It was 2.4 MiB with nobody connected.

</details>

## What's in it

<table>
<tr>
<td width="50%" valign="top">

**For everyone**
- Up to 8 people in a room
- Invite links that fill in the code and PIN
- A volume slider per person, 0 to 200%
- Push-to-talk with any key, or hold the mic on a phone
- Mic and speaker pickers
- Reload or lose Wi-Fi, and you get your seat back
- Keyboard: `M` to mute, `E` to exit

</td>
<td width="50%" valign="top">

**For the host**
- Mute or kick anyone
- Kicking changes the PIN, so they can't walk back in
- Lock the room, even to people with the PIN
- If the host drops, the longest-standing member takes over, and hands it back if the host returns within a minute

</td>
</tr>
</table>

<div align="center">
<img src="docs/home.png" alt="Home page: two halves, CREATE ROOM and JOIN ROOM" width="49%">
<img src="docs/host-controls.png" alt="Host controls: volume, mute and kick" width="49%">
<br><br>
<img src="docs/phone-room.png" alt="A room on a phone" width="26%">
&nbsp;&nbsp;&nbsp;&nbsp;
<img src="docs/phone-settings.png" alt="Settings on a phone" width="26%">
</div>

Two colours, one font, no cards. The home page is the two buttons.

## How it works

<img src="docs/architecture.svg" alt="Every browser in a room is connected to every other one. The Rust server only handles setup, and coturn relays the audio." width="100%">

**Your voice doesn't go through the app server.** Every browser has its own WebRTC connection to every other one. The Rust server only introduces them: it owns the rooms, codes and PINs, and passes along the setup messages.

By default, those connections pass through a relay, **coturn**, so nobody in the room learns your IP address. The audio is encrypted from browser to browser, so the relay can't listen in. Turn off **HIDE MY IP** in the settings and your browser connects directly where the network allows it, usually with less delay.

```mermaid
%%{init: {'theme':'base','themeVariables':{'primaryColor':'#DAD8D1','primaryTextColor':'#1C1C1C','primaryBorderColor':'#1C1C1C','actorBkg':'#DAD8D1','actorTextColor':'#1C1C1C','actorBorder':'#1C1C1C','noteBkgColor':'#1C1C1C','noteTextColor':'#DAD8D1','noteBorderColor':'#DAD8D1','signalColor':'#8a8984','signalTextColor':'#8a8984','actorLineColor':'#8a8984'}}}%%
sequenceDiagram
    participant K as KAI (joining)
    participant S as Rust server
    participant N as NOVA (in the room)
    K->>S: join KXMRP, PIN 4821
    S->>K: joined: who's here, relay login
    S->>N: KAI joined
    Note over K: only now asks for the mic
    K->>S: offer for NOVA
    S->>N: offer from KAI
    N->>S: answer for KAI
    S->>K: answer from NOVA
    K-->>N: encrypted voice, through the relay
    N-->>K: encrypted voice, through the relay
```

The newcomer always makes the call and everyone else only answers, so two people never call each other at the same moment.

### Why 8 people?

In a mesh, everyone sends their voice to everyone else. The app server never touches the audio, so it stays tiny, but the number of connections grows fast:

| People | Connections in the room | Voice streams each person uploads |
|:-:|:-:|:-:|
| 2 | 1 | 1 |
| 4 | 6 | 3 |
| **8** | **28** | **7** |
| 20 | 190 | 19 |

Bigger rooms need a media server (an SFU): everyone uploads once and the server sends out the copies. It also has to carry every second of audio. For small rooms, the mesh wins.

## Security

A 4-digit PIN has only 10,000 combinations, so the server does the heavy lifting.

- **Guessing one room:** 5 wrong PINs locks that IP out of the room for 5 minutes. After 30 wrong PINs from *anyone*, the room gets a new PIN.
- **Sweeping for rooms:** 20 failed tries a minute per IP, over about 8 million possible codes.
- **Invite links:** the PIN sits after the `#`, which browsers never send to the server.
- **Ask first:** the host can choose to approve each newcomer. Until then, someone waiting learns nothing about the room, not even who's in it.
- **Host powers** are checked on the server, not just hidden in the page.
- **Relay logins** are signed, made fresh for each person, and expire after 24 hours. The relay won't reach into the private network around it, including the cloud metadata service.
- **The browser** enforces a strict Content-Security-Policy, and other websites can't open connections to the server.

**Your IP address:** in a normal peer-to-peer call, everyone can see everyone's IP. Here it's hidden by default: your voice goes through the relay, and the page removes any other address before the setup messages leave. The cost is some delay and relay traffic. Without a relay (running it locally), calls are direct. A Cloudflare key is optional: with one set, their relay is used and coturn is the fallback.

## Things that broke, and what they taught me

**The relay ran out after four people.** Browsers reserve about three relay slots per connection, even for calls that end up direct. My limit of 12 looked generous and covered 4 of someone's 7 connections.

**Then my fix made it worse.** I capped the relay's total bandwidth to protect the bill. coturn reserves the full allowance for every slot up front, so the whole server was left with 10 slots.

**Background tabs lost their room.** Chrome can slow a hidden tab's timers to about one a minute. "Retry for 20 seconds" then meant "retry once and give up". It counts attempts now, not seconds.

**Better audio made bad networks worse, at first.** I turned on RED, where every packet carries a copy of the one before, so a lost packet costs nothing. Lost sound dropped tenfold, but a stream that should use 110 kbps used 530. When Chrome sees loss, it sends empty filler to test the bandwidth. That's useful for video and pure waste for a fixed-rate voice, so it's [switched off](client/src/lib/sdp.ts).

**The page was blank on the first deploy.** Browsers remove the microphone API completely on plain `http://`, so the code crashed on something that always existed on localhost.

## Run it yourself

With Docker, the whole app:

```bash
docker compose up --build      # http://localhost:8000
```

For development, in two terminals (needs [Rust](https://rustup.rs) and Node 22+):

```bash
cd server && cargo run
```

```bash
cd client && npm install && npm run dev      # http://localhost:5180
```

Tests:

```bash
cd server
cargo test                                               # 53 unit tests
cargo build && node --test scripts/signaling.test.mjs    # 25 end-to-end tests
```

<details>
<summary>Putting it on a server</summary>
<br>

It runs on one small VM (mine is an AWS `t4g.micro` with 1 GB of memory). Put these in a `.env` next to `docker-compose.yml`:

| Setting | Example | What it's for |
|:--|:--|:--|
| `SITE_ADDRESS` | `voice.example.org` | Caddy gets the HTTPS certificate for it |
| `WEB_PORT`, `HTTPS_PORT` | `80`, `443` | Public web ports |
| `COMPOSE_PROFILES` | `turn` | Also start the coturn relay |
| `TURN_HOST` | `voice.example.org` | Where browsers reach the relay |
| `TURN_SECRET` | `openssl rand -hex 32` | Signs relay logins. Keep it private |
| `TURN_EXTERNAL_IP` | `public-ip/private-ip` | Needed behind cloud NAT |

Open TCP 80 and 443, TCP and UDP 3478, and UDP 49152 to 65535.

Every push to `main` is linted, tested and built. If that passes, it deploys itself over an SSH key that can only run [one script](deploy/deploy.sh).

</details>

## Find your way around

```
client/    React + TypeScript    voice.ts is the WebRTC mesh, App.tsx runs the room
server/    Rust, tokio + axum    rooms.rs has the room rules, security.rs the limits
deploy/    coturn settings and the deploy script
```

<br>

<div align="center">

**[SQUACKROOM.DUCKDNS.ORG](https://squackroom.duckdns.org)**

<sub>Make a room. Send the link. Talk.</sub>

<sub>[MIT license](LICENSE)</sub>

</div>
