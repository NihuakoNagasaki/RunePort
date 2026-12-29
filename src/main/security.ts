import { randomBytes, randomUUID, scrypt, timingSafeEqual } from 'node:crypto';
import { EndpointId, SecretKey } from '@number0/iroh';

export class UserError extends Error {}
export class PasswordRequired extends UserError {}
export function check(value: unknown, message: string): asserts value {
  if (!value) throw new UserError(message);
}
export function cleanName(value: unknown): string {
  check(typeof value === 'string', 'Введите имя.');
  const result = value.trim().replace(/[\p{Cc}\p{Cf}]/gu, '');
  check(result.length > 0 && result.length <= 48, 'Укажите имя длиной до 48 символов.');
  return result;
}
export function portNumber(value: unknown): number {
  check(
    typeof value === 'number' && Number.isInteger(value) && value >= 1 && value <= 65535,
    'Укажите порт от 1 до 65535.',
  );
  return value;
}
export function validateLobby(info: LobbyInfo): LobbyInfo {
  check(info && (info.kind === 'foundry' || info.kind === 'tcp'), 'Неизвестный тип лобби.');
  check(
    typeof info.prefix === 'string' && /^[a-zA-Z0-9_-]{0,64}$/.test(info.prefix),
    'Префикс пути может содержать только латинские буквы, цифры, дефис и подчёркивание.',
  );
  return {
    name: cleanName(info.name),
    kind: info.kind,
    port: portNumber(info.port),
    secure: info.kind === 'foundry' && info.secure === true,
    prefix: info.kind === 'foundry' ? info.prefix : '',
    locked: info.locked === true,
  };
}
export function validateSettings(input: Preferences): Preferences {
  const relay = input.relay.trim();
  if (relay) {
    check(URL.canParse(relay) && relay.length < 512, 'Укажите HTTPS-адрес ретранслятора iroh.');
    const url = new URL(relay);
    check(
      url.protocol === 'https:' && !url.username && !url.password && !url.search && !url.hash,
      'Нужен HTTPS-адрес без логина, пароля и параметров.',
    );
  }
  return {
    user: cleanName(input.user),
    foundryPort: portNumber(input.foundryPort),
    relay,
    tray: input.tray === true,
  };
}
export interface Verifier {
  salt: string;
  digest: string;
}
export interface Room {
  id: string;
  info: LobbyInfo;
  invite: string;
  privateKey?: string;
  verifier?: Verifier;
}
export function identity() {
  const key = SecretKey.generate();
  // Only the endpoint public key is used for discovery. The other 24 bytes are private to invitees.
  const ticket = Buffer.concat([key.public().toBytes(), randomBytes(24)]);
  return {
    privateKey: Buffer.from(key.toBytes()).toString('base64url'),
    invite: 'RP1-' + ticket.toString('base64url'),
  };
}
export function parseInvite(raw: string) {
  check(typeof raw === 'string' && raw.length < 256, 'Неверный формат ключа.');
  const invite = raw.trim();
  check(/^RP1-[A-Za-z0-9_-]{75}$/.test(invite), 'Вставьте полный ключ RunePort, начиная с RP1-.');
  const bytes = Buffer.from(invite.slice(4), 'base64url');
  check(bytes.toString('base64url') === invite.slice(4), 'Ключ повреждён.');
  try {
    return { invite, peer: EndpointId.fromBytes(bytes.subarray(0, 32)), token: bytes.subarray(32) };
  } catch {
    throw new UserError('Не удалось прочитать ключ приглашения.');
  }
}
export function matchesToken(token: unknown, expected: Buffer) {
  if (typeof token !== 'string' || token.length !== 32) return false;
  const bytes = Buffer.from(token, 'base64url');
  return bytes.length === expected.length && timingSafeEqual(bytes, expected);
}

// Tickets live only in this host instance. The authenticated iroh identity must
// match too, so another machine cannot resume with a copied ticket.
export class SessionTickets {
  private readonly tickets = new Map<string, { secret: Buffer; expires: number }>();
  issue(id: string) {
    this.revoke(id);
    this.prune();
    if (this.tickets.size >= 256) {
      const stale = [...this.tickets].find(([, v]) => Number.isFinite(v.expires));
      if (stale) this.revoke(stale[0]);
    }
    const secret = randomBytes(24);
    this.tickets.set(id, { secret, expires: Infinity });
    return secret.toString('base64url');
  }
  accepts(id: string, token: unknown) {
    const ticket = this.tickets.get(id);
    return !!ticket && ticket.expires > Date.now() && matchesToken(token, ticket.secret);
  }
  active(id: string) {
    const ticket = this.tickets.get(id);
    if (ticket) ticket.expires = Infinity;
  }
  pause(id: string, lifetime: number) {
    const ticket = this.tickets.get(id);
    if (ticket) ticket.expires = Date.now() + lifetime;
  }
  revoke(id: string) {
    this.tickets.get(id)?.secret.fill(0);
    this.tickets.delete(id);
  }
  prune() {
    for (const [id, ticket] of this.tickets) if (ticket.expires <= Date.now()) this.revoke(id);
  }
  clear() {
    for (const id of this.tickets.keys()) this.revoke(id);
  }
}
export function validatePassword(password: unknown): asserts password is string {
  check(typeof password === 'string' && password.length <= 128, 'Допустим пароль длиной до 128 символов.');
}
function derive(password: string, salt: string) {
  return new Promise<Buffer>((resolve, reject) => {
    scrypt(
      password,
      Buffer.from(salt, 'base64url'),
      32,
      { N: 131072, r: 8, p: 1, maxmem: 160 * 1024 * 1024 },
      (err, key) => (err ? reject(err) : resolve(key)),
    );
  });
}
export async function verify(password: string, verifier: Verifier) {
  validatePassword(password);
  return timingSafeEqual(await derive(password, verifier.salt), Buffer.from(verifier.digest, 'base64url'));
}
export async function makeRoom(input: LobbyInput, old?: Room): Promise<Room> {
  const info = validateLobby({ ...input, locked: false });
  validatePassword(input.password);
  let verifier = input.clearPassword ? undefined : old?.verifier;
  if (input.password) {
    check(input.password.trim().length >= 6, 'Используйте пароль длиной от 6 символов.');
    const salt = randomBytes(16).toString('base64url');
    verifier = { salt, digest: (await derive(input.password, salt)).toString('base64url') };
  }
  info.locked = !!verifier;
  return { ...(old ?? { ...identity(), id: randomUUID() }), info, verifier };
}
