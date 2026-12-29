import { Endpoint, EndpointAddr, EndpointId, RelayMode, type Connection } from '@number0/iroh';
import { UserError } from '../security';
import { deadline } from './tunnel';

export const ALPN = Buffer.from('runeport/tcp/1');
export interface Network {
  relay?: string;
  localTest?: boolean;
  testAddress?: string;
}
export async function endpoint(net: Network, secret?: string, guestKey?: Uint8Array) {
  const builder = Endpoint.builder();
  if (net.localTest) {
    builder.applyMinimal();
    builder.bindAddr('127.0.0.1:0');
    builder.bindAddr('[::1]:0');
  } else {
    builder.applyN0();
    if (net.relay) builder.relayMode(RelayMode.customFromUrls([net.relay]));
  }
  if (secret) {
    builder.secretKey(Buffer.from(secret, 'base64url'));
    builder.alpns([ALPN]);
  } else if (guestKey) builder.secretKey(guestKey);
  return builder.bind();
}

export async function connect(ep: Endpoint, peer: EndpointId, net: Network) {
  const addr = new EndpointAddr(
    peer,
    net.relay || undefined,
    net.localTest && net.testAddress ? [net.testAddress] : undefined,
  );
  const message = 'Не удалось найти лобби. Проверьте ключ, интернет и запуск лобби у ведущего.';
  try {
    if (!net.localTest) await deadline(ep.online(), 30000, 'Сеть iroh недоступна.');
    const pending = ep.connect(addr, ALPN);
    const conn = await deadline(pending, 40000, message).catch((e) => {
      void pending.then(
        (late) => hangup(late),
        () => {},
      );
      throw e;
    });
    if (!conn.remoteId().equals(peer)) {
      hangup(conn);
      throw new UserError('Адрес ведущего не совпадает с ключом.');
    }
    return conn;
  } catch (e) {
    if (e instanceof UserError) throw e;
    throw new UserError(message);
  }
}
export type CloseIntent = 'kick' | 'stop' | 'leave';
export function hangup(conn: Connection, intent?: CloseIntent) {
  try {
    conn.close(intent ? 41n : 0n, Buffer.from(intent ? 'runeport:' + intent : ''));
  } catch {}
}
export function isIntentional(reason: string, intent: CloseIntent) {
  return reason.includes('runeport:' + intent);
}
export function member(conn: Connection, name: string): Member {
  const path = conn.paths().find((p) => p.isSelected);
  return {
    id: conn.remoteId().toString(),
    name,
    path: !path ? 'waiting' : path.isIp ? 'direct' : 'relay',
    latency: Math.round(path?.rttMs ?? 0),
  };
}
export function keepAlive(conn: Connection, received: () => void) {
  const timer = setInterval(() => {
    try {
      conn.sendDatagram(Buffer.from([0]));
    } catch {}
  }, 4000);
  void (async () => {
    while (!conn.closeReason()) {
      await conn.readDatagram();
      received();
    }
  })()
    .catch(() => {})
    .finally(() => clearInterval(timer));
  return timer;
}
