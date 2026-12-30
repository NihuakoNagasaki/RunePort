import { test, type TestContext } from 'node:test';
import assert from 'node:assert/strict';
import { once } from 'node:events';
import { setTimeout as wait } from 'node:timers/promises';
import http from 'node:http';
import { WebSocket, WebSocketServer } from 'ws';
import { Lobby } from '../src/main/network/lobby';
import { PasswordQueue } from '../src/main/network/password-queue';
import { gamePath, isManagement, probeFoundry } from '../src/main/foundry';
import { makeRoom } from '../src/main/security';
import { LOOPBACK } from '../src/main/network/tunnel';

async function until(condition: () => boolean, ms = 10000) {
  const end = Date.now() + ms;
  while (!condition()) {
    if (Date.now() >= end) throw new Error('test condition timed out');
    await wait(25);
  }
}
async function fixture(t: TestContext, password = '') {
  let world = true,
    unavailable = false,
    delay = 0,
    setupRequests = 0;
  const server = http.createServer(async (req, res) => {
    if (unavailable && (req.url === '/' || req.url === '/socket.io/?transport=polling&sid=offline')) {
      res.writeHead(503);
      res.end('Overloaded');
      return;
    }
    if (req.url === '/socket.io/?transport=polling&sid=game') {
      res.end('playing');
      return;
    }
    if (req.url === '/') {
      if (delay) await wait(delay);
      if (res.destroyed) return;
      res.writeHead(302, { location: world ? '/join' : '/setup' });
      res.end();
    } else if (req.url?.toLowerCase().includes('setup')) {
      setupRequests++;
      res.end('Foundry Virtual Tabletop - Setup');
    } else if (req.url === '/join') res.end('Foundry Virtual Tabletop - Game');
    else req.pipe(res);
  });
  const ws = new WebSocketServer({ server });
  ws.on('connection', (socket) => socket.on('message', (data) => socket.send(data)));
  server.listen(0, LOOPBACK);
  await once(server, 'listening');
  const addr = server.address();
  assert.ok(addr && typeof addr !== 'string');
  const room = await makeRoom({
    name: 'Test',
    kind: 'foundry',
    port: addr.port,
    prefix: '',
    secure: false,
    password,
  });
  const ends: string[] = [];
  const host = new Lobby('Host', { localTest: true }, (message) => ends.push(message));
  const guests: Lobby[] = [];
  const guest = (name = 'Guest') => {
    const next = new Lobby(name, { localTest: true, testAddress: host.addressForTest }, () => {});
    guests.push(next);
    return next;
  };
  t.after(async () => {
    for (const socket of ws.clients) socket.terminate();
    ws.close();
    server.closeAllConnections();
    server.close();
    await Promise.all([...guests, host].map((lobby) => lobby.close()));
  });
  return {
    host,
    room,
    guest,
    server,
    ws,
    ends,
    setWorld: (value: boolean) => {
      world = value;
    },
    setUnavailable: (value: boolean) => {
      unavailable = value;
    },
    setDelay: (value: number) => {
      delay = value;
    },
    setupRequests: () => setupRequests,
  };
}

async function monitoredGame(t: TestContext) {
  t.mock.timers.enable({ apis: ['Date', 'setInterval'], now: Date.now() });
  const f = await fixture(t);
  await f.host.host(f.room);
  const guest = f.guest();
  await guest.join(f.room.invite, '', 0);
  const base = 'http://127.0.0.1:' + guest.state()!.localPort;
  const gate = f.host['gate']!;
  const advance = async (ms: number) => {
    t.mock.timers.tick(ms);
    // Wait for the real HTTP probe started by the lobby's interval.
    await gate.inspect();
  };
  return { ...f, base, advance };
}

test('gate errors and HTTP 503 do not keep an unavailable game alive', { timeout: 10000 }, async (t) => {
  const f = await monitoredGame(t);
  f.setUnavailable(true);
  await f.advance(3000);
  for (let i = 0; i < 6; i++) {
    assert.ok(f.host.state());
    const reply = await fetch(f.base);
    assert.equal(reply.status, 503);
    assert.match(await reply.text(), /RunePort/);
    assert.equal((await fetch(f.base + '/setup')).status, 403);
    const failedPoll = await fetch(f.base + '/socket.io/?transport=polling&sid=offline');
    assert.equal(failedPoll.status, 503);
    assert.equal(await failedPoll.text(), 'Overloaded');
    assert.equal((await fetch(f.base + '/asset')).status, 200);
    await f.advance(15000);
  }
  assert.equal(f.host.state(), undefined);
  assert.equal(f.ends.length, 1);
  assert.match(f.ends[0], /перестал отвечать/);
});

test('healthy probe resets the timeout after temporary overload', { timeout: 10000 }, async (t) => {
  const f = await monitoredGame(t);
  f.setUnavailable(true);
  await f.advance(3000);
  await f.advance(87000);
  assert.ok(f.host.state());
  f.setUnavailable(false);
  await f.advance(3000);
  assert.equal((await fetch(f.base)).status, 200);
  f.setUnavailable(true);
  await f.advance(3000);
  await f.advance(87000);
  assert.ok(f.host.state());
  await f.advance(3000);
  assert.equal(f.ends.length, 1);
});

test('WebSocket and polling replies count during failed probes', { timeout: 10000 }, async (t) => {
  const f = await monitoredGame(t);
  const socket = new WebSocket(f.base.replace('http:', 'ws:'));
  await once(socket, 'open');
  f.setUnavailable(true);
  await f.advance(3000);
  await f.advance(60000);
  const message = once(socket, 'message');
  socket.send('playing');
  assert.equal((await message)[0].toString(), 'playing');
  await f.advance(60000);
  assert.ok(f.host.state());
  socket.terminate();
  const poll = await fetch(f.base + '/socket.io/?transport=polling&sid=game');
  assert.equal(poll.status, 200);
  assert.equal(await poll.text(), 'playing');
  await f.advance(87000);
  assert.ok(f.host.state());
  await f.advance(3000);
  assert.equal(f.ends.length, 1);
});

test(
  'six concurrent protected players pass through bounded verification FIFO',
  { timeout: 20000 },
  async (t) => {
    const password = 'unique password 123';
    const { host, room, guest } = await fixture(t, password);
    await host.host(room);
    const six = Array.from({ length: 6 }, (_v, i) => guest('Player ' + i));
    await Promise.all(six.map((g) => g.join(room.invite, password, 0)));
    assert.equal(host.state()?.members.length, 6);
    assert.ok(six.every((g) => g.state()?.reachable));
  },
);

test('password FIFO never exceeds two concurrent checks or six failures in a minute', async () => {
  const queue = new PasswordQueue();
  let active = 0,
    peak = 0,
    completed = 0;
  const results = await Promise.all(
    Array.from({ length: 12 }, () =>
      queue.check(
        async () => {
          active++;
          peak = Math.max(peak, active);
          await wait(10);
          active--;
          completed++;
          return false;
        },
        () => false,
      ),
    ),
  );
  assert.equal(peak, 2);
  assert.equal(completed, 6);
  assert.equal(results.filter((r) => r === 'busy').length, 6);
  queue.close();
});

test('Foundry management paths and ambiguous targets cannot be forwarded', () => {
  for (const target of ['/setup', '/SeTuP/', '/%73etup', '/auth', '/license', '/api/setup']) {
    assert.ok(isManagement(gamePath(target, '')!), target);
  }
  for (const target of [
    'http://localhost/setup',
    '//localhost/setup',
    '/abc/../setup',
    '/%252fsetup',
    '/%2fsetup',
    '/%5csetup',
  ]) {
    assert.equal(gamePath(target, ''), undefined, target);
  }
  assert.ok(isManagement(gamePath('/world/setup', 'world')!));
  assert.equal(gamePath('/world/modules/test/setup.js', 'world'), '/modules/test/setup.js');
});

test(
  'direct Setup requests are blocked, ordinary game and WS work, closing world terminates existing pipes',
  { timeout: 16000 },
  async (t) => {
    const f = await fixture(t);
    await f.host.host(f.room);
    const g = f.guest();
    await g.join(f.room.invite, '', 0);
    const base = 'http://127.0.0.1:' + g.state()!.localPort;
    assert.equal(await (await fetch(base)).text(), 'Foundry Virtual Tabletop - Game');
    for (const target of ['/setup', '/%73etup', '/auth', '/license', '/update', '/api/setup']) {
      assert.equal((await fetch(base + target)).status, 403, target);
    }
    assert.equal(f.setupRequests(), 0);
    const socket = new WebSocket(base.replace('http:', 'ws:'));
    await once(socket, 'open');
    const reply = once(socket, 'message');
    socket.send('game data');
    assert.equal((await reply)[0].toString(), 'game data');
    const closed = once(socket, 'close');
    f.setWorld(false);
    await until(() => f.host.state() === undefined);
    await closed;
    await until(() => g.state() === undefined);
    assert.equal(f.ends.length, 1);
    assert.equal(f.setupRequests(), 0);
    const refused = new Lobby('Host 2', { localTest: true }, () => {});
    t.after(() => refused.close());
    await assert.rejects(refused.host(f.room), /Setup/);
  },
);

test(
  'slow probe above old four-second limit never shuts still-active game',
  { timeout: 25000 },
  async (t) => {
    const f = await fixture(t);
    await f.host.host(f.room);
    const g = f.guest();
    await g.join(f.room.invite, '', 0);
    const url = 'ws://127.0.0.1:' + g.state()!.localPort;
    const socket = new WebSocket(url);
    await once(socket, 'open');
    f.setDelay(5000);
    const probe = f.host['gate']!.inspect(true);
    for (let i = 0; i < 6; i++) {
      const reply = once(socket, 'message');
      socket.send('active game ' + i);
      assert.equal((await reply)[0].toString(), 'active game ' + i);
      await wait(1000);
    }
    assert.equal(await probe, 'game');
    assert.ok(f.host.state());
    assert.ok(g.state());
    assert.deepEqual(f.ends, []);
    f.setDelay(0);
    socket.terminate();
  },
);

test('closed TCP server is detected separately from slow game', { timeout: 15000 }, async (t) => {
  const f = await fixture(t);
  await f.host.host(f.room);
  f.server.closeAllConnections();
  f.server.close();
  assert.equal(await probeFoundry(f.room.info), 'offline');
  await until(() => !f.host.state());
  assert.equal(f.ends.length, 1);
});

test(
  'relay missing at initial host startup enters bounded recovery and clears when online',
  { timeout: 10000 },
  async (t) => {
    const f = await fixture(t);
    let ready = false;
    f.host['relayReady'] = () => ready;
    await f.host.host(f.room);
    assert.equal(f.host.state()?.reachable, false);
    assert.equal(f.host.state()?.recovery, undefined);
    assert.ok(f.host['initialRelayDeadline'] > Date.now());
    f.host['initialRelayDeadline'] = Date.now() - 1;
    await until(() => !!f.host.state()?.recovery, 3500);
    const recovery = f.host.state()!.recovery!;
    assert.ok(recovery.expiresAt - Date.now() <= 300000);
    ready = true;
    f.host.retryNow();
    await until(() => !f.host.state()?.recovery);
    assert.equal(f.host.state()?.reachable, true);
  },
);

test('opaque Foundry HTTPS cannot bypass management guard; generic TCP remains explicit mode', async (t) => {
  const f = await fixture(t);
  await assert.rejects(f.host.host({ ...f.room, info: { ...f.room.info, secure: true } }), /HTTPS/);
  assert.equal(f.host.state(), undefined);
});

test(
  'direct Setup HTML is refused even if the previous mode probe said game',
  { timeout: 12000 },
  async (t) => {
    let world = true;
    const server = http.createServer((req, res) => {
      res.setHeader('content-type', 'text/html');
      if (world) {
        res.end('<html><body data-view="join">Foundry Virtual Tabletop</body></html>');
      } else
        res.end('<html><title>Foundry - Setup</title><body class="vtt setup">DO NOT FORWARD</body></html>');
    });
    server.listen(0, LOOPBACK);
    await once(server, 'listening');
    const addr = server.address();
    assert.ok(addr && typeof addr !== 'string');
    const room = await makeRoom({
      name: 'Test',
      kind: 'foundry',
      port: addr.port,
      prefix: '',
      secure: false,
      password: '',
    });
    const host = new Lobby('Host', { localTest: true }, () => {});
    t.after(async () => {
      server.closeAllConnections();
      server.close();
      await host.close();
    });
    await host.host(room);
    const guest = new Lobby('Guest', { localTest: true, testAddress: host.addressForTest }, () => {});
    t.after(() => guest.close());
    await guest.join(room.invite, '', 0);
    const base = 'http://127.0.0.1:' + guest.state()!.localPort;
    assert.match(await (await fetch(base)).text(), /data-view="join"/);
    world = false;
    // Force the stale cached game status to exercise the proxy response check,
    // not solely the host's periodic detector.
    host['gate']!['checkedAt'] = Date.now();
    const response = await fetch(base);
    assert.equal(response.status, 403);
    assert.doesNotMatch(await response.text(), /DO NOT FORWARD/);
    await until(() => !host.state());
  },
);
