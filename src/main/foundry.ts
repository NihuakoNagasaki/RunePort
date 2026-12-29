import { readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';
import net from 'node:net';
import http from 'node:http';
import https from 'node:https';
import { LOOPBACK } from './network/tunnel';

export function foundryConfig(localAppData: string): RuneState['foundry'] {
  const root = join(localAppData, 'FoundryVTT', 'Config');
  const defaults = { upnp: null, admin: null, port: 30000, prefix: '', secure: false };
  try {
    const cfg = JSON.parse(readFileSync(join(root, 'options.json'), 'utf8').replace(/^\uFEFF/, ''));
    let admin = false;
    try {
      admin = statSync(join(root, 'admin.txt')).size > 0;
    } catch {}
    return {
      upnp: cfg.upnp !== false,
      admin,
      port: Number.isInteger(cfg.port) && cfg.port >= 1 && cfg.port <= 65535 ? cfg.port : 30000,
      prefix:
        typeof cfg.routePrefix === 'string' && /^[a-zA-Z0-9_-]+$/.test(cfg.routePrefix)
          ? cfg.routePrefix
          : '',
      secure: !!(cfg.sslKey && cfg.sslCert),
    };
  } catch {
    return defaults;
  }
}

export function foundryUrl(info: LobbyInfo, port: number, browserHost = LOOPBACK) {
  if (info.kind !== 'foundry') return '';
  return (
    (info.secure ? 'https://' : 'http://') +
    browserHost +
    ':' +
    port +
    '/' +
    (info.prefix ? info.prefix + '/' : '')
  );
}

export async function available(info: LobbyInfo): Promise<boolean> {
  if (info.kind === 'tcp') {
    return new Promise((resolve) => {
      const socket = net.createConnection(info.port, LOOPBACK);
      function done(ok: boolean) {
        socket.destroy();
        resolve(ok);
      }
      socket.setTimeout(2500, () => done(false));
      socket.once('connect', () => done(true));
      socket.once('error', () => done(false));
    });
  }
  // Check only the chosen local service. Never follow redirects, forward credentials or scan the network.
  return new Promise((resolve) => {
    const client = info.secure ? https : http;
    const req = client.get(foundryUrl(info, info.port), { agent: false }, (res) => {
      const location = res.headers.location?.split(/[?#]/)[0] || '';
      const redirect =
        /^30[12378]$/.test(String(res.statusCode)) &&
        /\/(setup|join|game|license|auth|players|update|stream)\/?$/.test(location);
      let body = '';
      if (redirect) {
        finish(true);
        return;
      }
      res.setEncoding('utf8');
      res.on('data', (chunk) => {
        body += chunk;
        if (/Foundry\s*(?:Virtual Tabletop|VTT)|foundry\.m?js|foundry\.css/i.test(body)) finish(true);
        else if (body.length > 65536) finish(false);
      });
      res.once('end', () => finish(false));
      res.once('error', () => finish(false));
    });
    const timer = setTimeout(() => finish(false), 4000);
    function finish(ok: boolean) {
      clearTimeout(timer);
      resolve(ok);
      req.destroy();
    }
    req.once('error', () => finish(false));
  });
}
