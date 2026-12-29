import { test, type TestContext } from 'node:test';
import assert from 'node:assert/strict';
import { once } from 'node:events';
import { setTimeout as wait } from 'node:timers/promises';
import http from 'node:http';
import net from 'node:net';
import { WebSocket, WebSocketServer } from 'ws';
import { Lobby } from '../src/main/network/lobby';
import { RECOVERY_MS, Recovery, SessionEnded } from '../src/main/network/reconnect';
import { LOOPBACK } from '../src/main/network/tunnel';
import { makeRoom, SessionTickets } from '../src/main/security';

async function until(condition: () => boolean, ms = 5000) {
  const end = Date.now() + ms;
  while (!condition()) {
    if (Date.now() >= end) throw new Error('Время ожидания состояния истекло');
    await wait(15);
  }
}
async function fixture(t: TestContext) {
  const service = http.createServer((req, res) => {
    if (req.url === '/') {
      res.writeHead(302, { location: '/join' });
      res.end();
    } else res.end('Foundry Virtual Tabletop');
  });
  const ws = new WebSocketServer({ server: service });
  ws.on('connection', (client) => client.on('message', (msg) => client.send(msg)));
  service.listen(0, LOOPBACK);
  await once(service, 'listening');
  const addr = service.address();
  assert.ok(addr && typeof addr !== 'string');
  const password = 'единственный вход';
  const room = await makeRoom({
    name: 'Дракон',
    kind: 'foundry',
    port: addr.port,
    password,
    prefix: '',
    secure: false,
  });
  const ends: string[] = [];
  const host = new Lobby('Ведущий', { localTest: true }, (m) => ends.push(m));
  const guest = new Lobby(
    'Игрок',
    {
      localTest: true,
      get testAddress() {
        return host.addressForTest;
      },
    },
    (m) => ends.push(m),
  );
  t.after(async () => {
    for (const c of ws.clients) c.terminate();
    ws.close();
    service.closeAllConnections();
    service.close();
    await guest.close();
    await host.close();
  });
  await host.host(room);
  const saved = await guest.join(room.invite, password, 0);
  assert.ok(!JSON.stringify(saved).includes(guest['ticket']!));
  const id = host.state()!.members[0].id;
  const port = guest.state()!.localPort;
  const url = guest.state()!.url;
  const drop = () => host['peers'].get(id)!.conn.close(0n, Buffer.from('test outage'));
  return { guest, host, port, url, id, drop, ends };
}
test('Паузы 1, 2, 5, 10, 15 секунд, без параллельных попыток, общий лимит 5 минут', async (t) => {
  t.mock.timers.enable({ apis: ['Date', 'setTimeout'], now: 100 });
  let attempts = 0,
    ended = 0;
  const retry = new Recovery(
    async () => {
      attempts++;
      return false;
    },
    () => ended++,
  );
  retry.start();
  retry.start();
  for (const ms of [1000, 2000, 5000, 10000, 15000, 15000]) {
    const state = retry.state!;
    assert.equal(state.nextAt - Date.now(), ms);
    t.mock.timers.tick(ms);
    retry.retryNow();
    assert.equal(attempts, state.attempt + 1);
    await Promise.resolve();
  }
  assert.equal(RECOVERY_MS, 300000);
  t.mock.timers.tick(RECOVERY_MS);
  await Promise.resolve();
  assert.equal(ended, 1);
  assert.equal(retry.state, undefined);
});
test('Отмена и истечение срока во время попытки не оставляют фоновых таймеров', async (t) => {
  t.mock.timers.enable({ apis: ['Date', 'setTimeout'], now: 100 });
  let done!: (ok: boolean) => void,
    ended = 0;
  const retry = new Recovery(
    () => new Promise((res) => (done = res)),
    () => ended++,
  );
  retry.start();
  retry.retryNow();
  retry.stop();
  done(false);
  await Promise.resolve();
  t.mock.timers.tick(RECOVERY_MS);
  assert.equal(ended, 0);
  assert.equal(retry.state, undefined);
  retry.start();
  retry.retryNow();
  t.mock.timers.tick(RECOVERY_MS);
  done(true);
  await Promise.resolve();
  assert.equal(ended, 1);
  assert.equal(retry.state, undefined);
});
test('Явный отказ ведущего завершает повторы', async () => {
  let end = '';
  const retry = new Recovery(
    async () => {
      throw new SessionEnded('Отказ');
    },
    (msg) => {
      end = msg;
    },
  );
  retry.start();
  retry.retryNow();
  await Promise.resolve();
  assert.equal(end, 'Отказ');
  assert.equal(retry.state, undefined);
});
test('Ключ восстановления привязан к устройству, отзывается и истекает', (t) => {
  t.mock.timers.enable({ apis: ['Date'], now: 100 });
  const tickets = new SessionTickets(),
    token = tickets.issue('A');
  assert.equal(tickets.accepts('B', token), false);
  assert.equal(tickets.accepts('A', token), true);
  tickets.pause('A', RECOVERY_MS);
  t.mock.timers.tick(RECOVERY_MS);
  assert.equal(tickets.accepts('A', token), false);
  const next = tickets.issue('A');
  tickets.revoke('A');
  assert.equal(tickets.accepts('A', next), false);
});

test('Обрыв и вход без пароля на прежнем порту, HTTP и новый WebSocket', { timeout: 15000 }, async (t) => {
  const { guest, host, drop, port, url, ends, id } = await fixture(t);
  const socket = new WebSocket('ws://127.0.0.1:' + port);
  await once(socket, 'open');
  const closed = once(socket, 'close');
  drop();
  await closed;
  await until(() => !!guest.state()?.recovery);
  assert.equal(guest.state()?.reachable, false);
  assert.equal(guest.state()?.localPort, port);
  const other = net.createServer();
  const conflict = once(other, 'error');
  other.listen(port, LOOPBACK);
  assert.equal((await conflict)[0].code, 'EADDRINUSE');
  const during = net.createConnection(port, LOOPBACK);
  during.on('error', () => {});
  await new Promise<void>((resolve) => during.once('close', () => resolve()));
  await until(() => guest.state()?.reachable === true && !guest.state()?.recovery);
  assert.deepEqual(ends, []);
  assert.equal(host.state()?.members.length, 1);
  assert.equal(host.state()?.members[0].id, id);
  assert.equal(guest.state()?.url, url);
  assert.equal(await (await fetch('http://127.0.0.1:' + port)).text(), 'Foundry Virtual Tabletop');
  const fresh = new WebSocket('ws://127.0.0.1:' + port);
  await once(fresh, 'open');
  const response = once(fresh, 'message');
  fresh.send('После восстановления');
  assert.equal((await response)[0].toString(), 'После восстановления');
  fresh.terminate();
  drop();
  await until(() => !!guest.state()?.recovery);
  guest.retryNow();
  await until(() => guest.state()?.reachable === true);
  assert.equal(guest.state()!.localPort, port);
});

test(
  'При потере сетевой службы ведущий и игрок восстанавливают свои идентификаторы',
  { timeout: 16000 },
  async (t) => {
    const { host, guest, id, url, ends } = await fixture(t);
    const identity = host['ep']!.id().toString();
    await host['ep']!.close();
    await until(() => !!host.state()?.recovery && !!guest.state()?.recovery);
    host.retryNow();
    await until(() => host.state()?.reachable === true);
    assert.equal(host['ep']!.id().toString(), identity);
    guest.retryNow();
    await until(() => guest.state()?.reachable === true);
    assert.equal(guest.state()?.url, url);
    assert.equal(host.state()?.members[0].id, id);
    await guest['ep']!.close();
    await until(() => !!guest.state()?.recovery);
    guest.retryNow();
    await until(() => guest.state()?.reachable === true);
    assert.equal(host.state()?.members[0].id, id);
    assert.deepEqual(ends, []);
  },
);

test(
  'Потерянное уведомление об исключении не позволяет восстановить сеанс',
  { timeout: 10000 },
  async (t) => {
    const { host, guest, drop, id, ends } = await fixture(t);
    drop();
    await until(() => !!guest.state()?.recovery);
    host.kick(id);
    guest.retryNow();
    await until(() => !guest.state());
    assert.equal(host.state()?.members.length, 0);
    assert.match(ends[0], /отозвал/);
  },
);
test('Ручная отмена закрывает порт и прекращает попытки', { timeout: 10000 }, async (t) => {
  const { host, guest, drop, port } = await fixture(t);
  drop();
  await until(() => !!guest.state()?.recovery);
  await guest.close();
  guest.retryNow();
  const fresh = net.createServer();
  fresh.listen(port, LOOPBACK);
  await once(fresh, 'listening');
  fresh.close();
  await wait(1150);
  assert.equal(guest.state(), undefined);
  assert.equal(host.state()!.members.length, 0);
  assert.equal(guest['ticket'], undefined);
});
test('Отмена во время входа блокирует запоздалый результат', { timeout: 10000 }, async (t) => {
  const { host, guest, drop } = await fixture(t);
  drop();
  await until(() => !!guest.state()?.recovery);
  guest.retryNow();
  assert.equal(guest.state()?.recovery?.nextAt, 0);
  await guest.close();
  await wait(250);
  assert.equal(guest.state(), undefined);
  assert.equal(host.state()?.members.length, 0);
});
