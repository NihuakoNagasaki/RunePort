import { test } from 'node:test';
import assert from 'node:assert/strict';
import { once } from 'node:events';
import { randomBytes } from 'node:crypto';
import { setTimeout as wait } from 'node:timers/promises';
import http from 'node:http';
import net from 'node:net';
import { WebSocket, WebSocketServer } from 'ws';
import { Lobby } from '../src/main/network/lobby';
import { identity, makeRoom, parseInvite, validateLobby, validateSettings } from '../src/main/security';
import { LOOPBACK } from '../src/main/network/tunnel';
import { ALPN, endpoint, hangup } from '../src/main/network/transport';
import { EndpointAddr } from '@number0/iroh';

const local = { localTest: true };
const password = 'Случайный пароль 763';
const input: LobbyInput = {
  name: 'Партия',
  kind: 'foundry',
  port: 30000,
  secure: false,
  prefix: '',
  password,
};
async function listen(server: net.Server) {
  server.listen(0, LOOPBACK);
  await once(server, 'listening');
  const addr = server.address();
  assert.ok(addr && typeof addr !== 'string');
  return addr.port;
}
test('Публичный адрес без секрета приглашения не даёт доступ к TCP', { timeout: 8000 }, async (t) => {
  let count = 0;
  const service = net.createServer((socket) => {
    count++;
    socket.destroy();
  });
  const room = await makeRoom({ ...input, kind: 'tcp', port: await listen(service), password: '' });
  const host = new Lobby('Ведущий', local, () => {});
  const client = await endpoint(local);
  t.after(async () => {
    service.close();
    await client.close();
    await host.close();
  });
  await host.host(room);
  const target = new EndpointAddr(parseInvite(room.invite).peer, null, [host.addressForTest!]);
  const conn = await client.connect(target, ALPN);
  const stream = await conn.openBi();
  await stream.send.writeAll(Buffer.from([1]));
  await wait(150);
  assert.equal(count, 1, 'Разрешена только проверка при запуске');
  assert.equal(host.state()?.members.length, 0);
  hangup(conn);
});

test(
  'Серия ошибок пароля ограничивается, запрошенный порт остаётся закрытым',
  { timeout: 20000 },
  async (t) => {
    const service = net.createServer((socket) => socket.destroy());
    const room = await makeRoom({ ...input, kind: 'tcp', port: await listen(service) });
    const host = new Lobby('Ведущий', local, () => {});
    t.after(async () => {
      service.close();
      await host.close();
    });
    await host.host(room);
    for (let i = 0; i < 7; i++) {
      const guest = new Lobby('Игрок', { ...local, testAddress: host.addressForTest }, () => {});
      try {
        await assert.rejects(
          guest.join(room.invite, 'неправильно', 0),
          i === 6 ? /Слишком много/ : /Неверный пароль/,
        );
        assert.equal(guest.state(), undefined);
        assert.equal(host.state()?.members.length, 0);
      } finally {
        await guest.close();
      }
    }
  },
);
test('Профиль сохраняет приглашение, проверяет порт, префикс, пароль и адрес ретранслятора', async () => {
  const room = await makeRoom(input);
  const updated = await makeRoom({ ...input, name: 'Вечер', password: '' }, room);
  assert.equal(updated.invite, room.invite);
  assert.equal(updated.verifier?.digest, room.verifier?.digest);
  assert.ok(!JSON.stringify(room).includes(password));
  assert.notEqual(identity().invite, room.invite);
  assert.throws(() => parseInvite(room.invite.slice(4)));
  for (const port of [0, -1, 0.1, 65536, NaN]) assert.throws(() => validateLobby({ ...room.info, port }));
  assert.throws(() => validateLobby({ ...room.info, prefix: '../bad' }));
  assert.throws(() =>
    validateSettings({ user: 'Test', foundryPort: 30000, relay: 'file:///path', tray: false }),
  );
});

test('Отказ в запуске, когда вместо Foundry отвечает посторонний веб-сервер', async (t) => {
  const server = http.createServer((_, res) => res.end('hello'));
  t.after(() => {
    server.close();
  });
  const host = new Lobby('Ведущий', local, () => {});
  t.after(() => host.close());
  await assert.rejects(
    host.host(await makeRoom({ ...input, password: '', port: await listen(server) })),
    /не найден/,
  );
});
test(
  'Лобби Foundry, проверка ключа и пароля, HTTP, WebSocket, отключение и перезапуск',
  { timeout: 35000 },
  async (t) => {
    const server = http.createServer((req, res) => {
      if (req.url === '/') {
        res.writeHead(302, { Location: '/join' });
        res.end();
      } else if (req.url === '/join') res.end('Foundry Virtual Tabletop');
      else req.pipe(res);
    });
    const ws = new WebSocketServer({ server });
    ws.on('connection', (socket) => socket.on('message', (data) => socket.send(data)));
    const room = await makeRoom({ ...input, port: await listen(server) });
    const host = new Lobby('Ведущий', local, () => {});
    const all = [host];
    t.after(async () => {
      for (const guest of ws.clients) guest.terminate();
      ws.close();
      server.closeAllConnections();
      server.close();
      await Promise.all(all.map((a) => a.close()));
    });
    await host.host(room);
    const netOptions = { ...local, testAddress: host.addressForTest };
    for (const [invite, pass, expected] of [
      [room.invite.slice(0, 52) + 'abcde' + room.invite.slice(57), password, /Ключ/],
      [room.invite, '', /нужен пароль/],
      [room.invite, 'bad', /Неверный пароль/],
    ] as const) {
      const bad = new Lobby('Лишний', netOptions, () => {});
      all.push(bad);
      await assert.rejects(bad.join(invite, pass, 0), expected);
      assert.equal(bad.state(), undefined);
      await bad.close();
    }
    assert.equal(host.state()?.members.length, 0);
    const guest = new Lobby('Маг', netOptions, () => {});
    const second = new Lobby('Воин', netOptions, () => {});
    all.push(guest, second);
    await Promise.all([guest.join(room.invite, password, 0), second.join(room.invite, password, 0)]);
    assert.equal(host.state()?.members.length, 2);
    const port = guest.state()!.localPort;
    const url = 'http://127.0.0.1:' + port;
    assert.match(guest.state()!.url, /^http:\/\/rp-[a-f0-9]+\.localhost:/);
    const results = await Promise.all(Array.from({ length: 8 }, async () => (await fetch(url)).text()));
    assert.ok(results.every((s) => s === 'Foundry Virtual Tabletop'));
    const payload = randomBytes(3 * 1024 * 1024);
    const response = await fetch(url + '/echo', { method: 'POST', body: payload });
    assert.equal(Buffer.compare(Buffer.from(await response.arrayBuffer()), payload), 0);
    const socket = new WebSocket('ws://127.0.0.1:' + port);
    await once(socket, 'open');
    const received = once(socket, 'message');
    socket.send('Ход игрока');
    assert.equal((await received)[0].toString(), 'Ход игрока');
    const closed = once(socket, 'close');
    host.kick(host.state()!.members.find((p) => p.name === 'Маг')!.id);
    await closed;
    await wait(100);
    assert.equal(guest.state(), undefined);
    assert.equal(guest['recovery'].state, undefined);
    assert.equal(guest['ticket'], undefined);
    assert.equal(host.state()?.members.length, 1);
    assert.ok(second.state());
    await host.close();
    await wait(120);
    assert.equal(second.state(), undefined);
    assert.equal(second['recovery'].state, undefined);
    const restarted = new Lobby('Ведущий', local, () => {});
    all.push(restarted);
    await restarted.host(room);
    const newGuest = new Lobby('Маг', { ...local, testAddress: restarted.addressForTest }, () => {});
    all.push(newGuest);
    await newGuest.join(room.invite, password, 0);
    assert.equal(newGuest.state()?.id !== undefined, true);
  },
);

test(
  'Ручной TCP без пароля, сервер первым отправляет данные, занятый порт',
  { timeout: 10000 },
  async (t) => {
    const server = net.createServer((sock) => {
      sock.on('error', () => {});
      sock.end('hello');
    });
    const room = await makeRoom({ ...input, kind: 'tcp', password: '', port: await listen(server) });
    const host = new Lobby('Ведущий', local, () => {});
    const all = [host];
    t.after(async () => {
      server.close();
      await Promise.all(all.map((a) => a.close()));
    });
    await host.host(room);
    const opts = { ...local, testAddress: host.addressForTest };
    const busy = new Lobby('Один', opts, () => {});
    const guest = new Lobby('Два', opts, () => {});
    all.push(busy, guest);
    await assert.rejects(busy.join(room.invite, '', room.info.port), /порт/);
    await busy.close();
    await guest.join(room.invite, '', 0);
    const client = net.createConnection(guest.state()!.localPort, LOOPBACK);
    assert.equal((await once(client, 'data'))[0].toString(), 'hello');
    client.destroy();
  },
);

test('TCP сохраняет обратное направление после FIN от любой стороны', { timeout: 12000 }, async (t) => {
  const service = net.createServer({ allowHalfOpen: true });
  const sockets = new Set<net.Socket>();
  const track = (socket: net.Socket) => {
    sockets.add(socket);
    socket.once('close', () => sockets.delete(socket));
    socket.on('error', () => socket.destroy());
  };
  // The host checks availability before any guest connects.
  const room = await makeRoom({ ...input, kind: 'tcp', password: '', port: await listen(service) });
  const host = new Lobby('Host', local, () => {});
  t.after(async () => {
    for (const socket of sockets) socket.destroy();
    service.close();
    await host.close();
  });
  const probe = once(service, 'connection');
  await host.host(room);
  (await probe)[0].destroy();
  const player = new Lobby('Player', { ...local, testAddress: host.addressForTest }, () => {});
  t.after(() => player.close());
  await player.join(room.invite, '', 0);

  const readAll = async (socket: net.Socket) => {
    const chunks: Buffer[] = [];
    socket.on('data', (chunk) => chunks.push(chunk));
    await once(socket, 'end');
    return Buffer.concat(chunks);
  };
  for (const clientFirst of [true, false]) {
    const accepted = once(service, 'connection');
    const client = net.createConnection({
      host: LOOPBACK,
      port: player.state()!.localPort,
      allowHalfOpen: true,
    });
    track(client);
    const [server] = (await accepted) as [net.Socket];
    track(server);
    const [sender, responder] = clientFirst ? [client, server] : [server, client];
    const closed = Promise.all([once(sender, 'close'), once(responder, 'close')]);
    const request = readAll(responder);
    const response = readAll(sender);
    sender.end('request');
    assert.equal((await request).toString(), 'request');
    const payload = randomBytes(256 * 1024 + 1);
    responder.end(payload);
    assert.ok((await response).equals(payload), 'После FIN должен прийти полный ответ');
    await closed;
  }
});
