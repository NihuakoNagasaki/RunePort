import { once } from 'node:events';
import net from 'node:net';
import type { BiStream, Connection } from '@number0/iroh';
import { UserError } from '../security';

export const LOOPBACK = '127.0.0.1';
export const MAX_STREAMS = 40;

export function deadline<T>(task: Promise<T>, ms: number, message: string): Promise<T> {
  let timer: NodeJS.Timeout;
  const expired = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new UserError(message)), ms);
  });
  return Promise.race([task, expired]).finally(() => clearTimeout(timer));
}

function abort(stream: BiStream) {
  void stream.send.reset(1n).catch(() => {});
  void stream.recv.stop(1n).catch(() => {});
}

// Each TCP connection owns one independent QUIC stream, including its half-closes.
async function bridge(socket: net.Socket, stream: BiStream, upstreamActivity: () => void = () => {}) {
  if (socket.destroyed) {
    abort(stream);
    return;
  }
  const { send, recv } = stream;
  socket.setNoDelay(true);
  const closed = () => {
    if (!socket.readableEnded || !socket.writableFinished) abort(stream);
  };
  socket.once('close', closed);
  try {
    await Promise.all([
      (async () => {
        for await (const chunk of socket) {
          upstreamActivity();
          await send.writeAll(chunk);
        }
        if (!socket.readableEnded) throw new Error('TCP reset');
        await send.finish();
      })(),
      (async () => {
        for (;;) {
          const bytes = await recv.read(65536);
          if (!bytes.length) break;
          if (socket.destroyed) throw new Error('TCP closed');
          if (!socket.write(bytes)) {
            const signal = AbortSignal.timeout(60000);
            await once(socket, 'drain', { signal });
          }
        }
        socket.end();
      })(),
    ]);
  } catch {
    abort(stream);
    socket.destroy();
  } finally {
    socket.off('close', closed);
  }
}

export class Pipes {
  private sockets = new Set<net.Socket>();
  private stopped = false;
  private lastActivity = 0;
  get recentlyActive() {
    return this.lastActivity > 0 && Date.now() - this.lastActivity < 30000;
  }
  private track(socket: net.Socket) {
    this.sockets.add(socket);
    socket.on('error', () => socket.destroy());
    socket.once('close', () => this.sockets.delete(socket));
  }
  async host(stream: BiStream, port: number) {
    if (this.stopped || this.sockets.size >= MAX_STREAMS) {
      abort(stream);
      return;
    }
    const socket = new net.Socket({ allowHalfOpen: true });
    this.track(socket);
    try {
      // Only a fixed start marker is accepted. No address or port is supplied by the guest.
      const start = await deadline(stream.recv.readExact(1), 8000, 'Нет ответа.');
      if (start[0] !== 1 || this.stopped || socket.destroyed) throw new Error();
      const ready = once(socket, 'connect');
      socket.connect(port, LOOPBACK);
      await deadline(ready, 5000, 'Сервис не отвечает.');
      await bridge(socket, stream, () => {
        this.lastActivity = Date.now();
      });
    } catch {
      abort(stream);
      socket.destroy();
    }
  }
  async guest(socket: net.Socket, conn: Connection) {
    if (this.stopped || this.sockets.size >= MAX_STREAMS) {
      socket.destroy();
      return;
    }
    this.track(socket);
    try {
      const stream = await deadline(conn.openBi(), 10000, 'Сеть не отвечает.');
      if (this.stopped || socket.destroyed) {
        abort(stream);
        return;
      }
      await stream.send.writeAll(Buffer.from([1]));
      await bridge(socket, stream);
    } catch {
      socket.destroy();
    }
  }
  close() {
    this.stopped = true;
    for (const socket of this.sockets) socket.destroy();
    this.sockets.clear();
  }
}

// The listener belongs to the lobby, not to an individual transport connection.
// Never replay a previous TCP stream or buffer browser requests during an outage.
export async function listenLocal(
  port: number,
  target: () => { pipes: Pipes; conn: Connection } | undefined,
) {
  const server = net.createServer({ allowHalfOpen: true }, (socket) => {
    const active = target();
    if (!active) return socket.destroy();
    void active.pipes.guest(socket, active.conn);
  });
  try {
    server.listen({ host: LOOPBACK, port, exclusive: true });
    await once(server, 'listening');
    const address = server.address();
    if (!address || typeof address === 'string') throw new Error();
    return { server, port: address.port };
  } catch {
    server.close();
    throw new UserError('Не удалось занять локальный порт. Укажите другой или оставьте поле пустым.');
  }
}
