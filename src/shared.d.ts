type Kind = 'foundry' | 'tcp';
interface LobbyInfo {
  name: string;
  kind: Kind;
  port: number;
  secure: boolean;
  prefix: string;
  locked: boolean;
}
interface LobbyCard extends LobbyInfo {
  id: string;
  own: boolean;
}
interface Member {
  id: string;
  name: string;
  path: 'direct' | 'relay' | 'waiting';
  latency: number;
}
interface Preferences {
  user: string;
  foundryPort: number;
  relay: string;
  tray: boolean;
}
interface RecoveryState {
  attempt: number;
  nextAt: number;
  expiresAt: number;
}
interface RuneState {
  prefs: Preferences;
  cards: LobbyCard[];
  foundry: { upnp: boolean | null; admin: boolean | null; port: number; prefix: string; secure: boolean };
  session?: {
    id: string;
    own: boolean;
    since: number;
    localPort: number;
    url: string;
    members: Member[];
    reachable: boolean;
    recovery?: RecoveryState;
  };
  busy: string;
  notice: string;
}
interface LobbyInput {
  name: string;
  kind: Kind;
  port: number;
  password: string;
  prefix: string;
  secure: boolean;
  id?: string;
  clearPassword?: boolean;
}
type Action =
  | { op: 'state' | 'stop' | 'open' | 'dismiss' | 'refresh' | 'retry' | 'online' }
  | { op: 'host'; lobby: LobbyInput }
  | { op: 'resume'; id: string }
  | { op: 'copy' | 'rotate' | 'delete' | 'kick'; id: string }
  | { op: 'join'; invite: string; password: string; port: number; saved?: string }
  | { op: 'settings'; prefs: Preferences };
interface Reply {
  state: RuneState;
  error?: string;
  needsPassword?: boolean;
}
interface Window {
  rune: { send(action: Action): Promise<Reply> };
}
