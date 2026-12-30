import http, { type IncomingHttpHeaders, type IncomingMessage, type ServerResponse } from 'node:http';
import type { Duplex } from 'node:stream';
import { once } from 'node:events';
import {
  classifyFoundryPage,
  gamePath,
  isManagement,
  probeFoundry,
  redirectPath,
  type FoundryStatus,
} from '../foundry';
import { LOOPBACK } from './tunnel';

function headers(input: IncomingHttpHeaders, upgrade = false): IncomingHttpHeaders {
  const clean = { ...input };
  for (const header of String(input.connection || '')
    .toLowerCase()
    .split(',')
    .map((s) => s.trim())) {
    if (header && !(upgrade && header === 'upgrade')) delete clean[header];
  }
  for (const header of [
    'connection',
    'proxy-connection',
    'keep-alive',
    'te',
    'trailer',
    'transfer-encoding',
    'proxy-authenticate',
    'proxy-authorization',
    'forwarded',
  ])
    delete clean[header];
  for (const header of Object.keys(clean)) if (header.startsWith('x-forwarded-')) delete clean[header];
  if (upgrade) clean.connection = 'Upgrade';
  else delete clean.upgrade;
  return clean;
}

function forbidden(res: ServerResponse) {
  res.writeHead(403, {
    'content-type': 'text/plain; charset=utf-8',
    'cache-control': 'no-store',
  });
  res.end('RunePort: Foundry Setup is not shared.');
}
function unavailable(res: ServerResponse) {
  res.writeHead(503, {
    'content-type': 'text/plain; charset=utf-8',
    'cache-control': 'no-store',
  });
  res.end('RunePort: Foundry is not ready.');
}

// The gate is local to the host. Do not send guest traffic directly to
// Foundry's raw TCP listener, including on an HTTP keep-alive connection.
export class FoundryGate {
  private server: http.Server;
  private sockets = new Set<Duplex>();
  private upstream = new Set<http.ClientRequest>();
  private pending?: Promise<FoundryStatus>;
  private status: FoundryStatus = 'game';
  private checkedAt = Date.now();
  private inactiveSince?: number;
  private closed = false;
  port = 0;

  constructor(
    private readonly info: LobbyInfo,
    private readonly onSetup: () => void,
  ) {
    this.server = http.createServer((req, res) => void this.request(req, res).catch(() => res.destroy()));
    this.server.on(
      'upgrade',
      (req, socket, head) => void this.upgrade(req, socket, head).catch(() => socket.destroy()),
    );
    this.server.on('connect', (_req, socket) => socket.destroy());
    this.server.on('connection', (socket) => this.track(socket));
    this.server.on('clientError', (_err, socket) => socket.destroy());
  }
  private track(socket: Duplex) {
    this.sockets.add(socket);
    socket.on('error', () => socket.destroy());
    socket.once('close', () => this.sockets.delete(socket));
  }
  async start() {
    this.server.listen(0, LOOPBACK);
    await once(this.server, 'listening');
    const address = this.server.address();
    if (!address || typeof address === 'string') throw new Error('No local Foundry guard');
    this.port = address.port;
  }

  get inactiveMs() {
    return this.inactiveSince === undefined ? 0 : Date.now() - this.inactiveSince;
  }
  // During a failed probe, count only data from an established game session.
  // Gate errors, static assets and traffic sent by the guest are not evidence.
  private readonly gameData = () => {
    if (this.inactiveSince !== undefined) this.inactiveSince = Date.now();
  };
  inspect(force = false) {
    if (this.closed) return Promise.resolve<FoundryStatus>('setup');
    if (this.pending) return this.pending;
    if (!force && Date.now() - this.checkedAt < 1000) return Promise.resolve(this.status);
    this.pending = probeFoundry(this.info)
      .then((status) => {
        if (!this.closed) {
          this.status = status;
          this.checkedAt = Date.now();
          if (status === 'game') this.inactiveSince = undefined;
          else this.inactiveSince ??= this.checkedAt;
          if (status === 'setup') this.onSetup();
        }
        return status;
      })
      .finally(() => {
        this.pending = undefined;
      });
    return this.pending;
  }

  private path(req: IncomingMessage) {
    const path = gamePath(req.url || '', this.info.prefix);
    return path && !isManagement(path) ? path : undefined;
  }
  private managementRedirect(res: IncomingMessage) {
    const loc = res.headers.location;
    if (!loc) return false;
    const direct = redirectPath(loc, this.info);
    if (direct && isManagement(direct)) return true;
    try {
      const path = gamePath(new URL(loc, 'http://localhost/').pathname, this.info.prefix);
      return !!path && isManagement(path);
    } catch {
      return false;
    }
  }
  private async request(req: IncomingMessage, res: ServerResponse) {
    const path = this.path(req);
    if (!path) {
      req.resume();
      return forbidden(res);
    }
    // A new game/join/Socket.IO handshake must confirm game mode. Existing
    // asset requests and game pipes are not dropped on one slow health probe.
    const socketIO = /^\/socket\.io\/?$/.test(path);
    const query = socketIO ? new URLSearchParams(req.url?.split('?')[1]) : undefined;
    const polling = query?.get('transport') === 'polling' && !!query.get('sid');
    const handshake = path === '/' || /^\/(?:join|game)\/?$/.test(path) || (socketIO && !polling);
    if (
      this.closed ||
      this.status === 'setup' ||
      (handshake && (await this.inspect()) !== 'game') ||
      this.closed
    ) {
      req.resume();
      return unavailable(res);
    }
    const requestHeaders = headers(req.headers);
    // Inspect game navigation HTML as well as redirects; suppress compression only here.
    if (handshake) requestHeaders['accept-encoding'] = 'identity';
    const upstream = http.request(
      {
        hostname: LOOPBACK,
        port: this.info.port,
        path: req.url,
        method: req.method,
        headers: requestHeaders,
        agent: false,
      },
      (reply) => {
        if (this.managementRedirect(reply)) {
          reply.destroy();
          // Confirm world closing independently: a rejected admin action can
          // also redirect to auth while the game remains available.
          void this.inspect(true);
          return forbidden(res);
        }
        if (this.closed) {
          reply.destroy();
          return res.destroy();
        }
        if (handshake && /^text\/html\b/i.test(String(reply.headers['content-type'] || ''))) {
          void this.navigationReply(reply, res).catch(() => res.destroy());
          return;
        }
        res.writeHead(reply.statusCode || 502, headers(reply.headers));
        if (polling && res.statusCode >= 200 && res.statusCode < 300) {
          reply.once('end', this.gameData);
        }
        reply.on('error', () => res.destroy());
        reply.pipe(res);
      },
    );
    this.upstream.add(upstream);
    upstream.once('close', () => this.upstream.delete(upstream));
    upstream.once('error', () => (res.headersSent ? res.destroy() : unavailable(res)));
    req.once('aborted', () => upstream.destroy());
    req.once('error', () => upstream.destroy());
    res.once('close', () => {
      if (!res.writableEnded) upstream.destroy();
    });
    req.pipe(upstream);
  }
  // Keep the first 64 KiB of a navigation response behind the guard, so a
  // Setup HTML response without a redirect cannot escape during a mode change.
  private async navigationReply(reply: IncomingMessage, res: ServerResponse) {
    let chunks: Buffer[] = [];
    let total = 0;
    let started = false;
    const flush = async () => {
      if (classifyFoundryPage(Buffer.concat(chunks).toString('utf8')) === 'setup') {
        reply.destroy();
        void this.inspect(true);
        forbidden(res);
        return false;
      }
      if (this.closed || res.destroyed) return false;
      res.writeHead(reply.statusCode || 502, headers(reply.headers));
      started = true;
      for (const chunk of chunks) {
        if (!res.write(chunk)) await Promise.race([once(res, 'drain'), once(res, 'close')]);
        if (res.destroyed) return false;
      }
      chunks = [];
      return true;
    };
    for await (const part of reply) {
      if (this.closed || res.destroyed) return;
      const chunk = Buffer.from(part);
      if (!started) {
        chunks.push(chunk);
        total += chunk.length;
        if (total >= 65536 && !(await flush())) return;
      } else if (!res.write(chunk)) await Promise.race([once(res, 'drain'), once(res, 'close')]);
    }
    if (!started && !(await flush())) return;
    res.end();
  }
  private async upgrade(req: IncomingMessage, socket: Duplex, head: Buffer) {
    if (!this.path(req) || String(req.headers.upgrade).toLowerCase() !== 'websocket') {
      socket.end('HTTP/1.1 403 Forbidden\r\nConnection: close\r\nContent-Length: 0\r\n\r\n');
      return;
    }
    if (this.closed || (await this.inspect()) !== 'game' || this.closed || socket.destroyed) {
      socket.end('HTTP/1.1 503 Service Unavailable\r\nConnection: close\r\nContent-Length: 0\r\n\r\n');
      return;
    }
    const upstream = http.request({
      hostname: LOOPBACK,
      port: this.info.port,
      path: req.url,
      method: 'GET',
      headers: headers(req.headers, true),
      agent: false,
    });
    this.upstream.add(upstream);
    upstream.once('close', () => this.upstream.delete(upstream));
    upstream.once('response', (reply) => {
      if (this.managementRedirect(reply)) void this.inspect(true);
      reply.destroy();
      socket.destroy();
    });
    upstream.once('upgrade', (reply, remote, remoteHead) => {
      if (this.closed || socket.destroyed) return remote.destroy();
      this.track(remote);
      const lines = ['HTTP/1.1 101 Switching Protocols'];
      for (let i = 0; i < reply.rawHeaders.length; i += 2)
        lines.push(reply.rawHeaders[i] + ': ' + reply.rawHeaders[i + 1]);
      socket.write(lines.join('\r\n') + '\r\n\r\n');
      if (remoteHead.length) {
        this.gameData();
        socket.write(remoteHead);
      }
      if (head.length) remote.write(head);
      remote.on('data', this.gameData);
      socket.pipe(remote).pipe(socket);
      remote.once('close', () => socket.destroy());
      socket.once('close', () => remote.destroy());
    });
    upstream.once('error', () => socket.destroy());
    socket.once('close', () => upstream.destroy());
    upstream.end();
  }
  close() {
    if (this.closed) return;
    this.closed = true;
    this.server.close();
    for (const request of this.upstream) request.destroy();
    for (const socket of this.sockets) socket.destroy();
    this.upstream.clear();
    this.sockets.clear();
  }
}
