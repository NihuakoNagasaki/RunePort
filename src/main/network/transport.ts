import { Endpoint, EndpointAddr, EndpointId, RelayMode, type Connection } from '@number0/iroh';
import { UserError } from '../security';
import { deadline } from './tunnel';

export const ALPN = Buffer.from('runeport/tcp/1');
export interface Network {
  relay?: string;
  localTest?: boolean;
  testAddress?: string;
}
export async function endpoint(net: Network, secret?: string) {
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
  }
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
    const conn = await deadline(ep.connect(addr, ALPN), 40000, message);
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
export function hangup(conn: Connection) {
  try {
    conn.close(0n, Buffer.alloc(0));
  } catch {}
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
export function keepAlive(conn: Connection) {
  const timer = setInterval(() => {
    try {
      conn.sendDatagram(Buffer.from([0]));
    } catch {}
  }, 9000);
  void (async () => {
    while (!conn.closeReason()) await conn.readDatagram();
  })()
    .catch(() => {})
    .finally(() => clearInterval(timer));
  return timer;
}
