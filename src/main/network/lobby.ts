import { randomUUID } from 'node:crypto';
import type net from 'node:net';
import type { Connection, Endpoint, Incoming } from '@number0/iroh';
import { available, foundryUrl } from '../foundry';
import {
  check,
  cleanName,
  matchesToken,
  parseInvite,
  PasswordRequired,
  portNumber,
  Room,
  UserError,
  validateLobby,
  validatePassword,
  verify,
} from '../security';
import { connect, endpoint, hangup, keepAlive, member, Network } from './transport';
import { deadline, listenLocal, MAX_STREAMS, Pipes } from './tunnel';

type Hello = { name: string; token: string };
type Result =
  { code: 'invalid' | 'password' | 'wrong' | 'busy' } | { code: 'ok'; info: LobbyInfo; host: string };
async function send(conn: Connection, value: unknown) {
  const stream = await conn.openUni();
  await stream.writeAll(Buffer.from(JSON.stringify(value)));
  await stream.finish();
}
async function receive<T>(conn: Connection): Promise<T> {
  const stream = await conn.acceptUni();
  return JSON.parse(Buffer.from(await stream.readToEnd(2048)).toString()) as T;
}

class Peer {
  pipes = new Pipes();
  timer: NodeJS.Timeout;
  constructor(
    readonly conn: Connection,
    readonly name: string,
  ) {
    this.timer = keepAlive(conn);
  }
  close() {
    clearInterval(this.timer);
    this.pipes.close();
    hangup(this.conn);
  }
}
export class Lobby {
  private ep?: Endpoint;
  private peers = new Map<string, Peer>();
  private pending = new Set<Connection>();
  private opening = 0;
  private checking = 0;
  private failures: number[] = [];
  private server?: net.Server;
  private watching?: NodeJS.Timeout;
  private stopped = false;
  private signalStop!: () => void;
  readonly stoppedPromise = new Promise<void>((resolve) => {
    this.signalStop = resolve;
  });
  private since = 0;
  private port = 0;
  private url = '';
  private current?: Room;
  constructor(
    private readonly user: string,
    private readonly network: Network,
    private readonly onEnd: (message: string) => void,
  ) {}

  get addressForTest() {
    return this.network.localTest ? this.ep?.boundSockets().find((a) => a.startsWith('127.')) : undefined;
  }
  state(): RuneState['session'] {
    if (!this.current || this.stopped || !this.since) return;
    return {
      id: this.current.id,
      own: !!this.current.privateKey,
      since: this.since,
      localPort: this.port,
      url: this.url,
      members: [...this.peers.values()].map((p) => member(p.conn, p.name)),
      reachable:
        !this.current.privateKey ||
        !!this.network.localTest ||
        !!this.ep?.homeRelayStatus().some((status) => status.isConnected),
    };
  }
  private async bind(secret?: string) {
    check(!this.stopped, 'Отменено.');
    const ep = await endpoint(this.network, secret);
    if (this.stopped) {
      await ep.close();
      throw new UserError('Отменено.');
    }
    this.ep = ep;
    return ep;
  }
  async host(room: Room) {
    check(room.privateKey && !this.ep, 'Неверный профиль лобби.');
    const info = room.info;
    check(
      await available(info),
      info.kind === 'foundry'
        ? 'Foundry VTT не найден на порту ' +
            info.port +
            '. Запустите Foundry и проверьте порт, HTTPS и префикс пути.'
        : 'Нет ответа на 127.0.0.1:' + info.port + '. Сначала запустите локальный сервис.',
    );
    const ep = await this.bind(room.privateKey);
    const invite = parseInvite(room.invite);
    check(ep.id().equals(invite.peer), 'Повреждён профиль лобби.');
    this.current = room;
    this.port = info.port;
    this.url = foundryUrl(info, this.port);
    this.since = Date.now();
    void this.acceptLoop(ep, room, invite.token).catch(() =>
      this.end('Сетевая служба остановилась. Запустите лобби заново.'),
    );
    if (info.kind === 'foundry') {
      let missed = 0;
      this.watching = setInterval(async () => {
        missed = (await available(info)) ? 0 : missed + 1;
        if (missed >= 2) this.end('Foundry перестал отвечать. Лобби закрыто.');
      }, 12000);
    }
  }
  private async acceptLoop(ep: Endpoint, room: Room, token: Buffer) {
    while (!this.stopped) {
      const incoming = await ep.acceptNext();
      if (!incoming) {
        this.end('Сетевое соединение закрыто.');
        return;
      }
      if (this.stopped || this.opening >= 12 || this.peers.size >= 24) {
        await incoming.refuse().catch(() => {});
        continue;
      }
      this.opening++;
      void this.accept(incoming, room, token)
        .catch(() => {})
        .finally(() => this.opening--);
    }
  }
  private async accept(incoming: Incoming, room: Room, token: Buffer) {
    const handshake = (await incoming.accept()).connect();
    let conn: Connection;
    try {
      conn = await deadline(handshake, 15000, 'Время ожидания истекло.');
    } catch {
      void handshake.then(hangup, () => {});
      return;
    }
    if (this.stopped) {
      hangup(conn);
      return;
    }
    this.pending.add(conn);
    try {
      const name = await deadline(this.authorize(conn, room, token), 75000, 'Время ожидания истекло.');
      if (this.stopped || !name) return;
      const id = conn.remoteId().toString();
      if (this.peers.has(id) || this.peers.size >= 24) return;
      const peer = new Peer(conn, name);
      this.peers.set(id, peer);
      this.pending.delete(conn);
      void this.forward(peer, room.info.port)
        .finally(() => {
          if (this.peers.get(id) === peer) this.peers.delete(id);
          peer.close();
        })
        .catch(() => {});
    } finally {
      if (this.pending.delete(conn)) hangup(conn);
    }
  }
  private async authorize(conn: Connection, room: Room, token: Buffer) {
    const reject = async (code: 'invalid' | 'wrong' | 'busy') => {
      await send(conn, { code });
      // Give the peer time to receive the error before closing QUIC.
      await deadline(conn.closed(), 2500, '').catch(() => {});
      return null;
    };
    const hello = await receive<Hello>(conn);
    if (!matchesToken(hello.token, token)) return reject('invalid');
    const name = cleanName(hello.name);
    if (room.verifier) {
      await send(conn, { code: 'password' });
      const password = await receive<string>(conn);
      validatePassword(password);
      this.failures = this.failures.filter((t) => t > Date.now() - 60000);
      if (this.failures.length >= 6 || this.checking >= 2) return reject('busy');
      this.checking++;
      let ok: boolean;
      try {
        ok = await verify(password, room.verifier);
      } finally {
        this.checking--;
      }
      if (!ok) {
        this.failures.push(Date.now());
        return reject('wrong');
      }
    }
    await send(conn, { code: 'ok', info: room.info, host: this.user });
    return name;
  }
  private async forward(peer: Peer, port: number) {
    peer.conn.setMaxConcurrentBiStreams(BigInt(MAX_STREAMS));
    while (!this.stopped) {
      const stream = await peer.conn.acceptBi();
      void peer.pipes.host(stream, port);
    }
  }
  private async authenticate(conn: Connection, token: Buffer, password: string) {
    await send(conn, { name: this.user, token: token.toString('base64url') });
    let answer = await receive<Result>(conn);
    if (answer.code === 'password') {
      if (!password) throw new PasswordRequired('Для входа нужен пароль лобби.');
      await send(conn, password);
      answer = await receive<Result>(conn);
    }
    if (answer.code === 'busy') throw new UserError('Слишком много попыток. Повторите через минуту.');
    if (answer.code === 'wrong') throw new PasswordRequired('Неверный пароль лобби.');
    check(answer.code === 'ok', 'Ключ недействителен. Запросите новый у ведущего.');
    return { info: validateLobby(answer.info), name: cleanName(answer.host) };
  }
  async join(raw: string, password: string, requested: number, saved?: Room): Promise<Room> {
    validatePassword(password);
    if (requested !== 0) portNumber(requested);
    const { invite, peer, token } = parseInvite(raw);
    const ep = await this.bind();
    const conn = await connect(ep, peer, this.network);
    if (this.stopped) {
      hangup(conn);
      throw new UserError('Отменено.');
    }
    this.pending.add(conn);
    const { info, name } = await deadline(
      this.authenticate(conn, token, password),
      78000,
      'Ведущий не ответил вовремя.',
    );
    check(!this.stopped, 'Отменено.');
    const host = new Peer(conn, name);
    this.pending.delete(conn);
    this.peers.set(peer.toString(), host);
    const local = await listenLocal(requested, host.pipes, conn);
    if (this.stopped) {
      local.server.close();
      throw new UserError('Отменено.');
    }
    this.server = local.server;
    this.server.on('error', () => this.end('Ошибка локального порта. Соединение закрыто.'));
    this.port = local.port;
    // Keep cookies and browser storage separate for each invited Foundry instance.
    this.url = foundryUrl(info, this.port, 'rp-' + peer.toString().slice(0, 24) + '.localhost');
    this.since = Date.now();
    this.current = { invite, id: saved?.id ?? randomUUID(), info };
    void conn.closed().then(
      () => this.end('Ведущий отключился или завершил сеанс.'),
      () => this.end('Соединение прервано.'),
    );
    return this.current;
  }
  kick(id: string) {
    check(this.current?.privateKey, 'Только ведущий может отключать участников.');
    this.peers.get(id)?.close();
    this.peers.delete(id);
  }
  private end(reason: string) {
    if (this.stopped) return;
    void this.close();
    this.onEnd(reason);
  }
  async close() {
    if (this.stopped) return;
    this.stopped = true;
    this.signalStop();
    clearInterval(this.watching);
    this.server?.close();
    for (const conn of this.pending) hangup(conn);
    this.pending.clear();
    for (const p of this.peers.values()) p.close();
    this.peers.clear();
    // TCP sockets and peer handles are already closed. Relay cleanup can take much longer.
    if (this.ep) await deadline(this.ep.close(), 550, '').catch(() => {});
  }
}
