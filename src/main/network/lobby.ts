import { randomUUID } from 'node:crypto';
import type net from 'node:net';
import type { Connection, Endpoint, Incoming } from '@number0/iroh';
import { available, foundryUrl, probeFoundry } from '../foundry';
import { FoundryGate } from './foundry-gate';
import {
  check,
  cleanName,
  matchesToken,
  parseInvite,
  PasswordRequired,
  portNumber,
  Room,
  SessionTickets,
  UserError,
  validateLobby,
  validatePassword,
  verify,
} from '../security';
import {
  connect,
  endpoint,
  hangup,
  keepAlive,
  member,
  Network,
  isIntentional,
  CloseIntent,
} from './transport';
import { deadline, listenLocal, MAX_STREAMS, Pipes } from './tunnel';
import { Recovery, RECOVERY_MS, SessionEnded } from './reconnect';
import { PasswordQueue } from './password-queue';

type Hello = {
  name: string;
  token: string;
  resumable?: boolean;
  resume?: string;
};
type Result =
  | { code: 'invalid' | 'password' | 'wrong' | 'busy' | 'expired' }
  | { code: 'ok'; info: LobbyInfo; host: string; ticket?: string };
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
  private lastSeen = Date.now();
  constructor(
    readonly conn: Connection,
    readonly name: string,
  ) {
    this.timer = keepAlive(conn, () => {
      this.lastSeen = Date.now();
    });
  }
  status(): Member {
    const info = member(this.conn, this.name);
    // Let iroh migrate paths without interrupting an established browser socket.
    if (Date.now() - this.lastSeen > 18000) return { ...info, path: 'waiting', latency: 0 };
    return info;
  }
  close(intent?: CloseIntent) {
    clearInterval(this.timer);
    hangup(this.conn, intent);
    this.pipes.close();
  }
}
export class Lobby {
  private ep?: Endpoint;
  private peers = new Map<string, Peer>();
  private pending = new Set<Connection>();
  private opening = 0;
  private readonly passwords = new PasswordQueue();
  private server?: net.Server;
  private watching?: NodeJS.Timeout;
  private gate?: FoundryGate;
  private stopped = false;
  private signalStop!: () => void;
  readonly stoppedPromise = new Promise<void>((resolve) => {
    this.signalStop = resolve;
  });
  private since = 0;
  private port = 0;
  private url = '';
  private current?: Room;
  private readonly tickets = new SessionTickets();
  private guestKey?: Uint8Array;
  private ticket?: string;
  private monitor?: NodeJS.Timeout;
  private hadRelay = false;
  private initialRelayDeadline = 0;
  private relayExhausted = false;
  private readonly recovery: Recovery;
  constructor(
    private readonly user: string,
    private readonly network: Network,
    private readonly onEnd: (message: string) => void,
    private readonly changed: () => void = () => {},
  ) {
    this.recovery = new Recovery(
      () => (this.current?.privateKey ? this.restoreHost() : this.restoreGuest()),
      (message) => {
        // Existing direct connections can still work without the signalling relay.
        if (this.current?.privateKey && this.ep && !this.ep.isClosed() && this.peers.size) {
          this.hadRelay = false;
          this.relayExhausted = true;
          this.changed();
          return;
        }
        this.end(message + ' Откройте лобби заново.');
      },
      changed,
    );
  }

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
      members: [...this.peers.values()].map((p) => p.status()),
      reachable: this.current.privateKey ? this.relayReady() : this.peers.size > 0,
      recovery: this.recovery.state,
    };
  }
  private async bind(secret?: string) {
    check(!this.stopped, 'Отменено.');
    const ep = await endpoint(this.network, secret, this.guestKey);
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
      !info.secure || info.kind !== 'foundry',
      'Режим Foundry HTTPS не поддерживает защиту Setup. Используйте HTTP Foundry внутри зашифрованного туннеля RunePort.',
    );
    if (info.kind === 'foundry') {
      const status = await probeFoundry(info);
      check(status !== 'setup', 'Foundry открыт в Setup. Запустите игровой мир перед открытием лобби.');
      check(
        status === 'game',
        'Foundry VTT не найден на порте ' + info.port + '. Запустите игровой мир и проверьте настройки.',
      );
      check(!this.stopped, 'Отменено.');
      this.gate = new FoundryGate(info, () =>
        this.end('Foundry перешел в Setup. Лобби закрыто для безопасности.'),
      );
      await this.gate.start();
    } else {
      check(
        await available(info),
        'Нет ответа на 127.0.0.1:' + info.port + '. Сначала запустите целевой сервер.',
      );
    }
    const ep = await this.bind(room.privateKey);
    const invite = parseInvite(room.invite);
    check(ep.id().equals(invite.peer), 'Повреждён профиль лобби.');
    this.current = room;
    this.port = info.port;
    this.url = foundryUrl(info, this.port);
    this.since = Date.now();
    this.hadRelay = this.relayReady();
    this.initialRelayDeadline = Date.now() + 12000;
    this.listen(ep, room, invite.token);
    this.monitor = setInterval(() => {
      this.tickets.prune();
      if (this.relayReady()) {
        this.hadRelay = true;
        this.relayExhausted = false;
        this.recovery.stop();
      } else if (this.relayExhausted && !this.peers.size) {
        this.end('Сеть недоступна. Лобби закрыто.');
      } else if (!this.relayExhausted && (this.hadRelay || Date.now() >= this.initialRelayDeadline)) {
        this.recovery.start();
      }
    }, 2000);
    if (this.gate) {
      let offline = 0;
      let unhealthySince = 0;
      let probing = false;
      this.watching = setInterval(async () => {
        if (this.stopped || probing) return;
        probing = true;
        try {
          const status = await this.gate!.inspect(true);
          if (this.stopped) return;
          if (status === 'setup') return; // gate closes synchronously on confirmation
          offline = status === 'offline' ? offline + 1 : 0;
          if (status === 'game' || [...this.peers.values()].some((p) => p.pipes.recentlyActive))
            unhealthySince = 0;
          else if (!unhealthySince) unhealthySince = Date.now();
          if (offline >= 2 || (unhealthySince && Date.now() - unhealthySince >= 90000)) {
            this.end('Foundry перестал отвечать. Лобби закрыто.');
          }
        } finally {
          probing = false;
        }
      }, 3000);
    }
  }
  private relayReady() {
    return (
      !!this.ep &&
      !this.ep.isClosed() &&
      (!!this.network.localTest || this.ep.homeRelayStatus().some((status) => status.isConnected))
    );
  }
  retryNow() {
    this.recovery.retryNow();
  }
  networkChanged() {
    if (this.stopped) return;
    if (this.recovery.state?.nextAt) this.retryNow();
    else {
      this.relayExhausted = false;
      void this.ep?.networkChange().catch(() => {});
    }
  }
  private listen(ep: Endpoint, room: Room, token: Buffer) {
    void this.acceptLoop(ep, room, token)
      .catch(() => {})
      .finally(() => {
        if (this.stopped || this.ep !== ep) return;
        this.ep = undefined;
        for (const conn of this.pending) hangup(conn);
        this.pending.clear();
        for (const [id, peer] of this.peers) {
          this.tickets.pause(id, RECOVERY_MS);
          peer.close();
        }
        this.peers.clear();
        void ep.close().catch(() => {});
        this.recovery.start();
      });
  }
  private async restoreHost() {
    const room = this.current!;
    if (!this.ep) {
      const ep = await this.bind(room.privateKey);
      this.listen(ep, room, parseInvite(room.invite).token);
    }
    if (this.relayReady()) return true;
    await deadline(this.ep!.networkChange(), 4000, 'Нет связи с ретранслятором.');
    return this.relayReady();
  }
  private async acceptLoop(ep: Endpoint, room: Room, token: Buffer) {
    while (!this.stopped) {
      const incoming = await ep.acceptNext();
      if (!incoming) return;
      if (this.stopped || this.opening >= 12) {
        await incoming.refuse().catch(() => {});
        continue;
      }
      this.opening++;
      void this.accept(ep, incoming, room, token)
        .catch(() => {})
        .finally(() => this.opening--);
    }
  }
  private async accept(ep: Endpoint, incoming: Incoming, room: Room, token: Buffer) {
    const handshake = (await incoming.accept()).connect();
    let conn: Connection;
    try {
      conn = await deadline(handshake, 15000, 'Время ожидания истекло.');
    } catch {
      void handshake.then(
        (conn) => hangup(conn),
        () => {},
      );
      return;
    }
    if (this.stopped || ep !== this.ep) {
      hangup(conn);
      return;
    }
    this.pending.add(conn);
    try {
      const auth = await deadline(this.authorize(conn, room, token), 75000, 'Время ожидания истекло.');
      if (this.stopped || ep !== this.ep || !auth) return;
      const id = conn.remoteId().toString();
      const previous = this.peers.get(id);
      if ((previous && !auth.resume) || (!previous && this.peers.size >= 24)) return;
      if (auth.resume && !this.tickets.accepts(id, auth.resume)) return;
      const ticket = auth.resume ?? (auth.resumable ? this.tickets.issue(id) : undefined);
      this.tickets.active(id);
      const peer = new Peer(conn, auth.name);
      this.peers.set(id, peer);
      previous?.close();
      this.pending.delete(conn);
      void send(conn, { code: 'ok', info: room.info, host: this.user, ticket })
        .then(() => this.forward(peer, this.gate?.port ?? room.info.port))
        .finally(() => {
          if (this.peers.get(id) === peer) {
            this.peers.delete(id);
            if (isIntentional(conn.closeReason() ?? '', 'leave')) this.tickets.revoke(id);
            else this.tickets.pause(id, RECOVERY_MS);
          }
          peer.close();
        })
        .catch(() => {});
    } finally {
      if (this.pending.delete(conn)) hangup(conn);
    }
  }
  private async authorize(conn: Connection, room: Room, token: Buffer) {
    const reject = async (code: 'invalid' | 'wrong' | 'busy' | 'expired') => {
      await send(conn, { code });
      // Give the peer time to receive the error before closing QUIC.
      await deadline(conn.closed(), 2500, '').catch(() => {});
      return null;
    };
    const hello = await receive<Hello>(conn);
    if (!matchesToken(hello.token, token)) return reject('invalid');
    const name = cleanName(hello.name);
    if (hello.resume !== undefined) {
      if (!this.tickets.accepts(conn.remoteId().toString(), hello.resume)) return reject('expired');
      return { name, resume: hello.resume };
    }
    if (room.verifier) {
      await send(conn, { code: 'password' });
      const password = await receive<string>(conn);
      validatePassword(password);
      const ok = await this.passwords.check(
        () => verify(password, room.verifier!),
        () => this.stopped || !this.pending.has(conn) || !!conn.closeReason(),
      );
      if (ok === 'busy') return reject('busy');
      if (!ok) return reject('wrong');
    }
    return { name, resumable: hello.resumable === true };
  }
  private async forward(peer: Peer, port: number) {
    peer.conn.setMaxConcurrentBiStreams(BigInt(MAX_STREAMS));
    while (!this.stopped) {
      const stream = await peer.conn.acceptBi();
      void peer.pipes.host(stream, port);
    }
  }
  private async authenticate(conn: Connection, token: Buffer, password: string, resume?: string) {
    await send(conn, {
      name: this.user,
      token: token.toString('base64url'),
      resumable: true,
      resume,
    });
    let answer = await receive<Result>(conn);
    if (resume && answer.code !== 'ok') {
      throw new SessionEnded('Ведущий завершил сеанс или отозвал доступ.');
    }
    if (answer.code === 'password') {
      if (!password) throw new PasswordRequired('Для входа нужен пароль лобби.');
      await send(conn, password);
      answer = await receive<Result>(conn);
    }
    if (answer.code === 'busy') throw new UserError('Слишком много попыток. Повторите через минуту.');
    if (answer.code === 'wrong') throw new PasswordRequired('Неверный пароль лобби.');
    check(answer.code === 'ok', 'Ключ недействителен. Запросите новый у ведущего.');
    if (answer.ticket !== undefined)
      check(
        typeof answer.ticket === 'string' && /^[a-zA-Z0-9_-]{32}$/.test(answer.ticket),
        'Ошибка подтверждения сеанса.',
      );
    if (resume && resume !== answer.ticket) throw new SessionEnded('Сеанс изменился.');
    return {
      info: validateLobby(answer.info),
      name: cleanName(answer.host),
      ticket: answer.ticket,
    };
  }
  private attach(conn: Connection, name: string) {
    const id = conn.remoteId().toString();
    const host = new Peer(conn, name);
    this.pending.delete(conn);
    this.peers.set(id, host);
    void conn
      .closed()
      .catch(() => '')
      .then((reason) => {
        if (this.stopped || this.peers.get(id) !== host) return;
        this.peers.delete(id);
        host.close();
        if (isIntentional(reason, 'kick')) return this.end('Ведущий отключил вас от лобби.');
        if (isIntentional(reason, 'stop')) return this.end('Ведущий остановил лобби.');
        if (!this.ticket) return this.end('Соединение прервано. Войдите в лобби заново.');
        this.recovery.start();
      });
  }
  private async restoreGuest() {
    const room = this.current!;
    const { peer, token } = parseInvite(room.invite);
    if (!this.ticket || !this.guestKey) throw new SessionEnded('Сеанс завершён.');
    const ep = this.ep && !this.ep.isClosed() ? this.ep : await this.bind();
    const conn = await connect(ep, peer, this.network);
    this.pending.add(conn);
    try {
      if (this.stopped || !this.ticket) return false;
      const { info, name } = await deadline(
        this.authenticate(conn, token, '', this.ticket),
        78000,
        'Ведущий не ответил вовремя.',
      );
      if (this.stopped || conn.closeReason()) return false;
      if (
        info.kind !== room.info.kind ||
        info.port !== room.info.port ||
        info.secure !== room.info.secure ||
        info.prefix !== room.info.prefix
      ) {
        throw new SessionEnded('Настройки лобби изменились.');
      }
      this.attach(conn, name);
      return true;
    } finally {
      if (this.pending.delete(conn)) hangup(conn);
    }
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
    const { info, name, ticket } = await deadline(
      this.authenticate(conn, token, password),
      78000,
      'Ведущий не ответил вовремя.',
    );
    check(!this.stopped, 'Отменено.');
    const local = await listenLocal(requested, () => this.peers.get(peer.toString()));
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
    this.ticket = ticket;
    if (ticket) this.guestKey = ep.secretKey().toBytes();
    this.attach(conn, name);
    return this.current;
  }
  kick(id: string) {
    check(this.current?.privateKey, 'Только ведущий может отключать участников.');
    this.tickets.revoke(id);
    this.peers.get(id)?.close('kick');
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
    this.recovery.stop();
    this.ticket = undefined;
    this.guestKey?.fill(0);
    this.guestKey = undefined;
    this.tickets.clear();
    this.passwords.close();
    clearInterval(this.monitor);
    clearInterval(this.watching);
    this.server?.close();
    this.gate?.close();
    for (const conn of this.pending) hangup(conn);
    this.pending.clear();
    for (const p of this.peers.values()) p.close(this.current?.privateKey ? 'stop' : 'leave');
    this.peers.clear();
    // TCP sockets and peer handles are already closed. Relay cleanup can take much longer.
    if (this.ep) await deadline(this.ep.close(), 550, '').catch(() => {});
  }
}
