import { readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';
import net from 'node:net';
import http from 'node:http';
import https from 'node:https';
import { LOOPBACK } from './network/tunnel';

export function foundryConfig(localAppData: string): RuneState['foundry'] {
  const root = join(localAppData, 'FoundryVTT', 'Config');
  const defaults = {
    upnp: null,
    admin: null,
    port: 30000,
    prefix: '',
    secure: false,
  };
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

export type FoundryStatus = 'game' | 'setup' | 'offline' | 'slow' | 'unknown';
const MANAGEMENT = new Set(['setup', 'auth', 'license', 'update', 'admin', 'shutdown']);

// Canonicalize only the pathname; do not forward absolute, escaped slash,
// dot-segment or ambiguous doubly-escaped targets into Foundry's routing.
export function gamePath(target: string, prefix: string): string | undefined {
  if (!target.startsWith('/') || target.startsWith('//')) return;
  let path: string;
  try {
    const raw = target.split('?')[0];
    if (/%(?:2f|5c|25)/i.test(raw)) return;
    path = decodeURIComponent(raw);
  } catch {
    return;
  }
  if (
    /[\\\\\x00-\x1f\x7f#]/.test(path) ||
    path.includes('//') ||
    path.split('/').some((s) => s === '.' || s === '..')
  )
    return;
  if (prefix) {
    if (path === '/' + prefix) return '/';
    if (!path.startsWith('/' + prefix + '/')) return;
    path = path.slice(prefix.length + 1);
  }
  return path.toLowerCase();
}

export function isManagement(path: string) {
  const segments = path.split('/').map((s) => s.split(';')[0]);
  return MANAGEMENT.has(segments[1]) || (segments[1] === 'api' && MANAGEMENT.has(segments[2]));
}

export function redirectPath(location: string | undefined, info: LobbyInfo): string | undefined {
  if (!location) return;
  try {
    const base = new URL(foundryUrl(info, info.port));
    const url = new URL(location, base);
    if (url.origin !== base.origin) return;
    return gamePath(url.pathname, info.prefix);
  } catch {
    return;
  }
}

export function classifyFoundryPage(body: string): FoundryStatus {
  if (
    /<(?:body|main|form)\b[^>]*(?:id|data-view)=["'](?:setup|auth|license|update)["']/i.test(body) ||
    /<body\b[^>]*class=["'][^"']*\b(?:setup|license|auth)\b[^"']*["']/i.test(body) ||
    /<title[^>]*>[^<]*(?:Foundry[^<]*(?:Setup|License)|(?:Setup|License)[^<]*Foundry)[^<]*<\/title>/i.test(
      body,
    )
  )
    return 'setup';
  if (/<(?:body|main|form)\b[^>]*(?:id|data-view)=["'](?:game|join|players|stream)["']/i.test(body))
    return 'game';
  return 'unknown';
}

export function probeFoundry(info: LobbyInfo, timeout = 15000): Promise<FoundryStatus> {
  return new Promise((resolve) => {
    const client = info.secure ? https : http;
    let finished = false;
    const req = client.get(foundryUrl(info, info.port), { agent: false }, (res) => {
      if (/^30[12378]$/.test(String(res.statusCode))) {
        const path = redirectPath(res.headers.location, info);
        if (path && isManagement(path)) return finish('setup');
        if (path && /^\/(join|game|players|stream)\/?$/.test(path)) return finish('game');
        return finish('unknown');
      }
      if (res.statusCode !== 200) return finish('unknown');
      let body = '';
      res.setEncoding('utf8');
      res.on('data', (chunk) => {
        body += chunk;
        // Prefer explicit page identity over the generic Foundry brand.
        if (body.length > 65536) inspect();
      });
      const inspect = () => finish(classifyFoundryPage(body));
      res.once('end', inspect);
      res.once('error', () => finish('slow'));
    });
    const timer = setTimeout(() => finish('slow'), timeout);
    function finish(status: FoundryStatus) {
      if (finished) return;
      finished = true;
      clearTimeout(timer);
      resolve(status);
      req.destroy();
    }
    req.once('error', (err: NodeJS.ErrnoException) =>
      finish(err.code === 'ECONNREFUSED' ? 'offline' : 'slow'),
    );
  });
}

export async function available(info: LobbyInfo): Promise<boolean> {
  if (info.kind === 'foundry') return (await probeFoundry(info)) === 'game';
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
