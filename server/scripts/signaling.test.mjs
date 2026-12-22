// End-to-end tests for the signaling server.
//
// Each test starts a fresh server on a random port, connects fake clients
// over real WebSockets, and checks what they receive.
//
// Run from server/:   cargo build && node --test scripts/signaling.test.mjs

import { test } from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";
import net from "node:net";

const BINARY = fileURLToPath(new URL("../target/debug/server", import.meta.url));

/** Start a server on a random port; stops itself when the test ends. */
async function startServer(t) {
  const port = 20000 + Math.floor(Math.random() * 40000);
  const proc = spawn(BINARY, [], { env: { ...process.env, PORT: String(port) } });
  t.after(() => proc.kill());

  await new Promise((resolve, reject) => {
    const onData = (chunk) => chunk.toString().includes("listening") && resolve();
    proc.stdout.on("data", onData);
    proc.stderr.on("data", onData);
    proc.on("exit", (code) => reject(new Error(`server exited (${code}). Did you run cargo build?`)));
  });
  return `ws://127.0.0.1:${port}/ws`;
}

/** A fake browser: sends JSON, and lets a test wait for the next message. */
async function connect(t, url) {
  const ws = new WebSocket(url);
  const queue = [];
  const waiters = [];
  ws.onmessage = (e) => {
    const msg = JSON.parse(e.data);
    const w = waiters.shift();
    w ? w(msg) : queue.push(msg);
  };
  await new Promise((resolve, reject) => {
    ws.onopen = resolve;
    ws.onerror = reject;
  });
  t.after(() => ws.close());

  return {
    ws,
    send: (msg) => ws.send(JSON.stringify(msg)),
    /** Next message from the server (fails after 2s). */
    next: () =>
      queue.length
        ? Promise.resolve(queue.shift())
        : new Promise((resolve, reject) => {
            waiters.push(resolve);
            setTimeout(() => reject(new Error("timed out waiting for a message")), 2000);
          }),
    /** Assert nothing else arrives in the next 200ms. */
    async expectSilence() {
      await new Promise((r) => setTimeout(r, 200));
      assert.deepEqual(queue, []);
    },
  };
}

/** Create a room as `name`; returns the client plus code and PIN. */
async function createRoom(t, url, name = "Ana") {
  const c = await connect(t, url);
  c.send({ type: "create", name });
  const created = await c.next();
  assert.equal(created.type, "created");
  assert.ok(created.iceServers.length > 0, "creator gets ICE servers too");
  assert.match(created.ticket, /^[0-9a-f]{32}$/, "creator gets a rejoin ticket");
  return { client: c, code: created.code, pin: created.pin, id: created.id, ticket: created.ticket };
}

async function joinRoom(t, url, code, pin, name) {
  const c = await connect(t, url);
  c.send({ type: "join", code, pin, name });
  return { client: c, reply: await c.next() };
}

const wrongPin = (pin) => (pin === "0000" ? "1111" : "0000");

test("create gives a 5-letter code and a 4-digit PIN", async (t) => {
  const url = await startServer(t);
  const { code, pin } = await createRoom(t, url);
  assert.match(code, /^[A-HJ-NP-Z]{5}$/); // no I or O
  assert.match(pin, /^\d{4}$/);
});

test("join: wrong PIN is refused, right PIN gets in, others are told (name cleaned)", async (t) => {
  const url = await startServer(t);
  const host = await createRoom(t, url, "Ana");

  const bad = await joinRoom(t, url, host.code, wrongPin(host.pin), "Ben");
  assert.deepEqual(bad.reply, { type: "error", error: "BAD_PIN" });

  const ben = await joinRoom(t, url, host.code.toLowerCase(), host.pin, " Ben-1! ");
  assert.equal(ben.reply.type, "joined");
  assert.equal(ben.reply.hostId, host.id);
  assert.deepEqual(ben.reply.peers, [{ id: host.id, name: "ANA", muted: false }]);
  assert.ok(ben.reply.iceServers.length > 0);

  assert.deepEqual(await host.client.next(), { type: "peer-joined", id: ben.reply.id, name: "BEN1" });
});

test("unknown room and garbage messages", async (t) => {
  const url = await startServer(t);
  const { reply } = await joinRoom(t, url, "ZZZZZ", "1234", "Ben");
  assert.deepEqual(reply, { type: "error", error: "NOT_FOUND" });

  const c = await connect(t, url);
  for (const bad of ["not json", '{"type":"explode"}', '{"type":"join","code":"AB","pin":"1234"}']) {
    c.ws.send(bad);
    assert.deepEqual(await c.next(), { type: "error", error: "BAD_REQUEST" });
  }
});

test("signals reach only the named peer; mute is broadcast", async (t) => {
  const url = await startServer(t);
  const host = await createRoom(t, url);
  const ben = await joinRoom(t, url, host.code, host.pin, "Ben");
  const cat = await joinRoom(t, url, host.code, host.pin, "Cat");
  await host.client.next(); // Ben joined
  await host.client.next(); // Cat joined
  await ben.client.next(); // Cat joined

  cat.client.send({ type: "signal", to: host.id, data: { sdp: "offer" } });
  assert.deepEqual(await host.client.next(), { type: "signal", from: cat.reply.id, data: { sdp: "offer" } });
  await ben.client.expectSilence();

  ben.client.send({ type: "mute", muted: true });
  const muted = { type: "peer-muted", id: ben.reply.id, muted: true };
  assert.deepEqual(await host.client.next(), muted);
  assert.deepEqual(await cat.client.next(), muted);
});

test("when the host leaves, the oldest member becomes host", async (t) => {
  const url = await startServer(t);
  const host = await createRoom(t, url);
  const ben = await joinRoom(t, url, host.code, host.pin, "Ben");
  const cat = await joinRoom(t, url, host.code, host.pin, "Cat");
  await cat.client.expectSilence();

  await ben.client.next(); // Cat joined

  host.client.send({ type: "leave" });
  assert.deepEqual(await cat.client.next(), { type: "peer-left", id: host.id });
  assert.deepEqual(await cat.client.next(), { type: "host-changed", id: ben.reply.id });
  await cat.client.expectSilence(); // only the new host gets the PIN

  assert.deepEqual(await ben.client.next(), { type: "peer-left", id: host.id });
  assert.deepEqual(await ben.client.next(), { type: "host-changed", id: ben.reply.id });
  assert.deepEqual(await ben.client.next(), { type: "pin-reset", pin: host.pin });
});

test("the room is deleted when the last person leaves", async (t) => {
  const url = await startServer(t);
  const host = await createRoom(t, url);
  host.client.send({ type: "leave" });
  await new Promise((r) => setTimeout(r, 100));

  const { reply } = await joinRoom(t, url, host.code, host.pin, "Ben");
  assert.deepEqual(reply, { type: "error", error: "NOT_FOUND" });
});

test("host can kick and reset the PIN; others can't", async (t) => {
  const url = await startServer(t);
  const host = await createRoom(t, url);
  const ben = await joinRoom(t, url, host.code, host.pin, "Ben");
  const cat = await joinRoom(t, url, host.code, host.pin, "Cat");
  await host.client.next();
  await host.client.next();
  await ben.client.next();

  // Ben isn't host: both are refused.
  ben.client.send({ type: "kick", id: cat.reply.id });
  assert.deepEqual(await ben.client.next(), { type: "error", error: "BAD_REQUEST" });
  ben.client.send({ type: "reset-pin" });
  assert.deepEqual(await ben.client.next(), { type: "error", error: "BAD_REQUEST" });

  host.client.send({ type: "kick", id: cat.reply.id });
  assert.deepEqual(await cat.client.next(), { type: "kicked" });
  assert.deepEqual(await ben.client.next(), { type: "peer-left", id: cat.reply.id });
  // The host hears that Cat left, and gets the new PIN kicking made
  // (these two can arrive in either order).
  const hostGot = [await host.client.next(), await host.client.next()];
  assert.ok(hostGot.some((m) => m.type === "peer-left" && m.id === cat.reply.id));
  const afterKick = hostGot.find((m) => m.type === "pin-reset");
  assert.ok(afterKick, "host should get pin-reset after a kick");
  assert.notEqual(afterKick.pin, host.pin);
  await ben.client.expectSilence(); // only the host is told the new PIN

  // Cat can't come back with the old PIN.
  const back = await joinRoom(t, url, host.code, host.pin, "Cat");
  assert.deepEqual(back.reply, { type: "error", error: "BAD_PIN" });

  host.client.send({ type: "reset-pin" });
  const reset = await host.client.next();
  assert.equal(reset.type, "pin-reset");
  assert.notEqual(reset.pin, afterKick.pin);
  await ben.client.expectSilence();

  const old = await joinRoom(t, url, host.code, afterKick.pin, "Dan");
  assert.deepEqual(old.reply, { type: "error", error: "BAD_PIN" });
  const fresh = await joinRoom(t, url, host.code, reset.pin, "Dan");
  assert.equal(fresh.reply.type, "joined");
});

test("host can mute someone for everyone; only they can unmute", async (t) => {
  const url = await startServer(t);
  const host = await createRoom(t, url);
  const ben = await joinRoom(t, url, host.code, host.pin, "Ben");
  const cat = await joinRoom(t, url, host.code, host.pin, "Cat");
  await host.client.next();
  await host.client.next();
  await ben.client.next();

  ben.client.send({ type: "force-mute", id: cat.reply.id });
  assert.deepEqual(await ben.client.next(), { type: "error", error: "BAD_REQUEST" });

  host.client.send({ type: "force-mute", id: cat.reply.id });
  assert.deepEqual(await cat.client.next(), { type: "force-muted" });
  const muted = { type: "peer-muted", id: cat.reply.id, muted: true };
  assert.deepEqual(await ben.client.next(), muted);
  assert.deepEqual(await host.client.next(), muted);

  cat.client.send({ type: "mute", muted: false });
  const unmuted = { type: "peer-muted", id: cat.reply.id, muted: false };
  assert.deepEqual(await ben.client.next(), unmuted);
  assert.deepEqual(await host.client.next(), unmuted);
});

test("host can lock the room so nobody new joins", async (t) => {
  const url = await startServer(t);
  const host = await createRoom(t, url);
  const ben = await joinRoom(t, url, host.code, host.pin, "Ben");
  await host.client.next();

  ben.client.send({ type: "lock", locked: true });
  assert.deepEqual(await ben.client.next(), { type: "error", error: "BAD_REQUEST" });

  host.client.send({ type: "lock", locked: true });
  assert.deepEqual(await host.client.next(), { type: "room-locked", locked: true });
  assert.deepEqual(await ben.client.next(), { type: "room-locked", locked: true });

  const cat = await joinRoom(t, url, host.code, host.pin, "Cat");
  assert.deepEqual(cat.reply, { type: "error", error: "LOCKED_ROOM" });

  host.client.send({ type: "lock", locked: false });
  assert.deepEqual(await host.client.next(), { type: "room-locked", locked: false });
  const dan = await joinRoom(t, url, host.code, host.pin, "Dan");
  assert.equal(dan.reply.type, "joined");
});

test("a username already in the room is refused", async (t) => {
  const url = await startServer(t);
  const host = await createRoom(t, url); // named ANA
  const second = await joinRoom(t, url, host.code, host.pin, "ana");
  assert.deepEqual(second.reply, { type: "error", error: "NAME_TAKEN" });
  await host.client.expectSilence(); // nobody joined
});

test("a username is required", async (t) => {
  const url = await startServer(t);
  const c = await connect(t, url);
  c.send({ type: "create", name: " !? " }); // nothing usable once cleaned
  assert.deepEqual(await c.next(), { type: "error", error: "BAD_REQUEST" });
  c.send({ type: "create" }); // no name at all
  assert.deepEqual(await c.next(), { type: "error", error: "BAD_REQUEST" });
});

test("rooms hold at most 8 people", async (t) => {
  const url = await startServer(t);
  const host = await createRoom(t, url);
  for (let i = 2; i <= 8; i++) {
    const { reply } = await joinRoom(t, url, host.code, host.pin, `P${i}`);
    assert.equal(reply.type, "joined");
  }
  const { reply } = await joinRoom(t, url, host.code, host.pin, "Ninth");
  assert.deepEqual(reply, { type: "error", error: "FULL" });
});

test("5 wrong PINs lock that room, even for the right PIN", async (t) => {
  const url = await startServer(t);
  const host = await createRoom(t, url);
  const c = await connect(t, url);
  for (let i = 0; i < 5; i++) {
    c.send({ type: "join", code: host.code, pin: wrongPin(host.pin), name: "Eve" });
    assert.deepEqual(await c.next(), { type: "error", error: "BAD_PIN" });
  }
  c.send({ type: "join", code: host.code, pin: host.pin, name: "Eve" });
  assert.deepEqual(await c.next(), { type: "error", error: "LOCKED" });
});

test("a busy shared IP can create and join freely", async (t) => {
  const url = await startServer(t);
  for (let i = 0; i < 25; i++) {
    const room = await createRoom(t, url);
    const ben = await joinRoom(t, url, room.code, room.pin, "Ben");
    assert.equal(ben.reply.type, "joined");
  }
});

test("a dropped member can come back through the invite link", async (t) => {
  const url = await startServer(t);
  const host = await createRoom(t, url);
  const ben = await joinRoom(t, url, host.code, host.pin, "Ben");
  ben.client.ws.close();
  await new Promise((r) => setTimeout(r, 100));
  const again = await joinRoom(t, url, host.code, host.pin, "Ben");
  assert.equal(again.reply.type, "joined");
  assert.equal(again.reply.peers.length, 1);
});

test("too many failed attempts from one IP are rate limited", async (t) => {
  const url = await startServer(t);
  const c = await connect(t, url);
  let last;
  for (let i = 0; i < 21; i++) {
    c.send({ type: "join", code: "ZZZZZ", pin: "1234", name: "Eve" });
    last = await c.next();
  }
  assert.deepEqual(last, { type: "error", error: "RATE_LIMITED" });
});

test("oversized messages close the connection", async (t) => {
  const url = await startServer(t);
  const c = await connect(t, url);
  const closed = new Promise((resolve) => (c.ws.onclose = resolve));
  c.ws.send("x".repeat(100 * 1024));
  await closed;
});

test("a dropped connection gets its seat back with the ticket", async (t) => {
  const url = await startServer(t);
  const host = await createRoom(t, url);
  const ben = await joinRoom(t, url, host.code, host.pin, "Ben");
  await host.client.next(); // Ben joined

  // The host's connection drops (no LEAVE): nobody is told they left (the
  // seat is kept), but Ben stands in as host meanwhile and gets the PIN.
  host.client.ws.close();
  assert.deepEqual(await ben.client.next(), { type: "host-changed", id: ben.reply.id });
  assert.deepEqual(await ben.client.next(), { type: "pin-reset", pin: host.pin });
  await ben.client.expectSilence();

  // Back on a new connection: same id, no PIN needed, host again.
  const back = await connect(t, url);
  back.send({ type: "rejoin", code: host.code, ticket: host.ticket });
  const reply = await back.next();
  assert.equal(reply.type, "joined");
  assert.equal(reply.id, host.id);
  assert.equal(reply.hostId, host.id);
  assert.deepEqual(reply.peers, [{ id: ben.reply.id, name: "BEN", muted: false }]);
  assert.deepEqual(await back.next(), { type: "pin-reset", pin: host.pin });
  assert.deepEqual(await ben.client.next(), { type: "host-changed", id: host.id });
});

test("rejoining works even when the IP is over the join limit", async (t) => {
  const url = await startServer(t);
  const host = await createRoom(t, url);

  // Everyone else on this IP (a college, say) uses up the join limit.
  const busy = await connect(t, url);
  let last;
  for (let i = 0; i < 21; i++) {
    busy.send({ type: "join", code: "ZZZZZ", pin: "1234", name: "Eve" });
    last = await busy.next();
  }
  assert.deepEqual(last, { type: "error", error: "RATE_LIMITED" });

  // The host's Wi-Fi blips: they still get their seat back.
  host.client.ws.close();
  const back = await connect(t, url);
  back.send({ type: "rejoin", code: host.code, ticket: host.ticket });
  assert.equal((await back.next()).type, "joined");
});

test("rejoining from a second connection replaces the first", async (t) => {
  const url = await startServer(t);
  const host = await createRoom(t, url);

  // Same ticket from another tab while the first is still connected.
  const tab2 = await connect(t, url);
  tab2.send({ type: "rejoin", code: host.code, ticket: host.ticket });
  assert.equal((await tab2.next()).type, "joined");
  assert.deepEqual(await host.client.next(), { type: "replaced" });

  // The first tab closing doesn't take the seat with it.
  host.client.ws.close();
  await new Promise((r) => setTimeout(r, 100));
  const ben = await joinRoom(t, url, host.code, host.pin, "Ben");
  assert.equal(ben.reply.type, "joined");
});

test("a wrong ticket is refused", async (t) => {
  const url = await startServer(t);
  const host = await createRoom(t, url);
  const eve = await connect(t, url);
  eve.send({ type: "rejoin", code: host.code, ticket: "0".repeat(32) });
  assert.deepEqual(await eve.next(), { type: "error", error: "NOT_FOUND" });
});

test("one address can't open more than 150 connections", async (t) => {
  const url = await startServer(t);
  const open = [];
  for (let i = 0; i < 150; i++) open.push(await connect(t, url));
  // The 31st is refused before the WebSocket even opens.
  await assert.rejects(connect(t, url));
  // Closing one frees a slot.
  open[0].ws.close();
  await new Promise((r) => setTimeout(r, 100));
  await connect(t, url);
});

test("a connection flooding messages is dropped", async (t) => {
  const url = await startServer(t);
  const host = await createRoom(t, url);
  const closed = new Promise((resolve) => host.client.ws.addEventListener("close", resolve));
  for (let i = 0; i < 400; i++) host.client.send({ type: "mute", muted: i % 2 === 0 });
  await closed; // well over the burst of 200: the server hangs up
});

test("a seat that moved away leaves its old connection with a new id", async (t) => {
  const url = await startServer(t);
  const host = await createRoom(t, url);
  const ben = await joinRoom(t, url, host.code, host.pin, "Ben");
  const tab2 = await connect(t, url);
  tab2.send({ type: "rejoin", code: host.code, ticket: ben.reply.ticket });
  await tab2.next();
  assert.deepEqual(await ben.client.next(), { type: "replaced" });

  // The replaced connection joins the same room again, as someone else.
  ben.client.send({ type: "join", code: host.code, pin: host.pin, name: "Cat" });
  const again = await ben.client.next();
  assert.equal(again.type, "joined");
  const ids = [again.id, ...again.peers.map((p) => p.id)];
  assert.equal(new Set(ids).size, 3, `ids must differ: ${ids}`);
});

/** A client that joins and then never reads what it's sent. */
async function joinWithoutReading(t, url, code, pin, name) {
  const { port } = new URL(url);
  const socket = net.connect(Number(port), "127.0.0.1");
  t.after(() => socket.destroy());
  socket.on("error", () => {}); // the server hanging up is the point
  await new Promise((r) => socket.once("connect", r));
  socket.write(
    "GET /ws HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" +
      "Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
  );
  await new Promise((r) => socket.once("data", r));
  socket.pause();
  // One masked text frame (mask of zeros), short enough for a 1-byte length.
  const body = Buffer.from(JSON.stringify({ type: "join", code, pin, name }));
  socket.write(Buffer.concat([Buffer.from([0x81, 0x80 | body.length, 0, 0, 0, 0]), body]));
}

test("a client that stops reading is dropped, not buffered forever", async (t) => {
  const url = await startServer(t);
  const host = await createRoom(t, url);
  const senders = [host.client];
  for (const name of ["S1", "S2", "S3", "S4", "S5"]) {
    senders.push((await joinRoom(t, url, host.code, host.pin, name)).client);
  }
  await joinWithoutReading(t, url, host.code, host.pin, "Stuck");
  const last = senders.at(-1);
  const { id } = await last.next(); // peer-joined

  // Still connected at first: the name is taken.
  const early = await joinRoom(t, url, host.code, host.pin, "Stuck");
  assert.equal(early.reply.error, "NAME_TAKEN");

  // Keep sending. The network's own buffers fill up first (tens of MB), then
  // the server has to wait, and gives up on them after 10 s. Their seat then
  // counts as away, so the name can be taken back.
  const data = "x".repeat(15 * 1024);
  const flood = (n) => {
    for (let i = 0; i < n; i++) for (const s of senders) s.send({ type: "signal", to: id, data });
  };
  flood(180); // just under the 200-message burst, then just under 50 a second
  let reply;
  for (let second = 0; second < 40 && reply?.type !== "joined"; second++) {
    await new Promise((r) => setTimeout(r, 1000));
    flood(45);
    reply = (await joinRoom(t, url, host.code, host.pin, "Stuck")).reply;
  }
  assert.equal(reply.type, "joined", "never dropped");
});

test("ask to join: wait, get let in, talk; refused people can try again", async (t) => {
  const url = await startServer(t);
  const host = await connect(t, url);
  host.send({ type: "create", name: "Ana", ask: true });
  const { code, pin, id: hostId } = await host.next();

  const ben = await joinRoom(t, url, code, pin, "Ben");
  assert.deepEqual(ben.reply, { type: "waiting" }); // nothing about who's inside
  const knock = await host.next();
  assert.equal(knock.type, "knock");
  assert.equal(knock.name, "BEN");

  // Not in yet: no signals, and no second join on the same connection.
  ben.client.send({ type: "signal", to: hostId, data: {} });
  assert.deepEqual(await ben.client.next(), { type: "error", error: "BAD_REQUEST" });

  host.send({ type: "answer-knock", id: knock.id, allow: true });
  const joined = await ben.client.next();
  assert.equal(joined.type, "joined");
  assert.equal(joined.ask, true);
  assert.equal((await host.next()).type, "peer-joined");
  assert.deepEqual(await host.next(), { type: "knock-gone", id: knock.id });
  ben.client.send({ type: "signal", to: hostId, data: { sdp: "offer" } });
  assert.equal((await host.next()).type, "signal"); // really a member now

  const cat = await joinRoom(t, url, code, pin, "Cat");
  host.send({ type: "answer-knock", id: (await host.next()).id, allow: false });
  assert.deepEqual(await cat.client.next(), { type: "error", error: "REFUSED" });
  assert.equal((await host.next()).type, "knock-gone");
  cat.client.send({ type: "join", code, pin, name: "Cat" });
  assert.deepEqual(await cat.client.next(), { type: "waiting" });

  // Closing the page while waiting clears the request.
  const again = await host.next();
  cat.client.ws.close();
  assert.deepEqual(await host.next(), { type: "knock-gone", id: again.id });
});

test("ask to join: leaving just as the host lets you in leaves no ghost", async (t) => {
  const url = await startServer(t);
  const host = await connect(t, url);
  host.send({ type: "create", name: "Ana", ask: true });
  let { code, pin } = await host.next();
  let letIn = 0;
  for (let i = 0; i < 30; i++) {
    const ben = await joinRoom(t, url, code, pin, "Ben");
    const { id } = await host.next();
    // Take turns at who's first, so both orders happen.
    const answer = () => host.send({ type: "answer-knock", id, allow: true });
    if (i % 2) answer();
    ben.client.send({ type: "leave" });
    if (!(i % 2)) answer();
    // Then ask for something with a known reply, to see where things ended up.
    await new Promise((r) => setTimeout(r, 30));
    host.send({ type: "reset-pin" });
    const seen = [];
    let reply = await host.next();
    for (; reply.type !== "pin-reset"; reply = await host.next()) seen.push(reply.type);
    pin = reply.pin;
    const count = (type) => seen.filter((s) => s === type).length;
    assert.equal(count("knock-gone"), 1);
    assert.equal(count("peer-joined"), count("peer-left"), `ghost: ${seen}`);
    letIn += count("peer-joined");
    // The connection can be used again straight away.
    ben.client.send({ type: "create", name: "Ben" });
    let m = await ben.client.next();
    while (m.type === "joined") m = await ben.client.next(); // sent before "leave" arrived
    assert.equal(m.type, "created");
    ben.client.ws.close();
    host.send({ type: "set-ask", ask: true });
    assert.equal((await host.next()).type, "room-ask");
  }
  t.diagnostic(`let in before leaving: ${letIn} of 30`);
});
