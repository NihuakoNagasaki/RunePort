import {
  app,
  BrowserWindow,
  clipboard,
  dialog,
  ipcMain,
  Menu,
  nativeImage,
  session,
  shell,
  Tray,
} from 'electron';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { foundryConfig } from './foundry';
import { Lobby } from './network/lobby';
import { check, identity, makeRoom, PasswordRequired, UserError, validateSettings } from './security';
import { Storage } from './storage';

app.setName('RunePort');
app.setAppUserModelId('io.runeport.desktop');
const root = app.getAppPath();
const page = join(root, 'src', 'renderer', 'index.html');
const profile = new Storage(join(app.getPath('userData'), 'profile.dat'));
const readFoundry = () => foundryConfig(process.env.LOCALAPPDATA || app.getPath('appData'));
let config = readFoundry();
let win: BrowserWindow;
let tray: Tray;
let lobby: Lobby | undefined;
let busy = '';
let notice = '';
let quitting = false;
let writing = false;

function state(): RuneState {
  return {
    prefs: profile.prefs,
    foundry: config,
    session: lobby?.state(),
    busy,
    notice,
    cards: profile.rooms.map((r) => ({ ...r.info, own: !!r.privateKey, id: r.id })),
  };
}
function find(id: string) {
  const room = profile.rooms.find((r) => r.id === id);
  check(room, 'Лобби не найдено.');
  return room;
}
async function stop() {
  const old = lobby;
  lobby = undefined;
  await old?.close();
}
async function start(action: Extract<Action, { op: 'host' | 'join' | 'resume' }>) {
  check(!lobby, 'Сначала завершите текущий сеанс.');
  notice = '';
  busy = action.op === 'join' ? 'Подключение к ведущему…' : 'Запуск лобби…';
  const next = new Lobby(
    profile.prefs.user,
    { relay: profile.prefs.relay },
    (reason) => {
      if (lobby === next) {
        lobby = undefined;
        notice = reason;
        updateTray();
      }
    },
    updateTray,
  );
  lobby = next;
  try {
    if (action.op === 'join') {
      const saved = action.saved
        ? find(action.saved)
        : profile.rooms.find((r) => r.invite === action.invite.trim());
      check(!saved?.privateKey, 'Это ваше лобби. Запустите его в разделе «Мои лобби».');
      const room = await Promise.race([
        next.join(saved?.invite ?? action.invite, action.password, action.port, saved),
        next.stoppedPromise,
      ]);
      if (room && lobby === next) await profile.put(room);
    } else {
      config = readFoundry();
      const id = action.op === 'resume' ? action.id : action.lobby.id;
      const old = id ? find(id) : undefined;
      check(!old || old.privateKey, 'Изменять можно только свои лобби.');
      const room = action.op === 'host' ? await makeRoom(action.lobby, old) : find(action.id);
      if (lobby !== next) return;
      await Promise.race([next.host(room), next.stoppedPromise]);
      if (lobby === next) await profile.put(room);
    }
  } catch (e) {
    if (lobby !== next) return;
    await stop();
    throw e;
  } finally {
    busy = '';
    updateTray();
  }
}
async function perform(action: Action) {
  switch (action.op) {
    case 'host':
    case 'join':
    case 'resume':
      return start(action);
    case 'copy': {
      const room = find(action.id);
      check(room.privateKey, 'Только ведущий может копировать приглашение.');
      clipboard.writeText(room.invite);
      return;
    }
    case 'open': {
      const url = lobby?.state()?.url;
      check(
        url &&
          /^https?:\/\/(?:127\.0\.0\.1|rp-[a-f0-9]{24}\.localhost):\d+\/(?:[a-zA-Z0-9_-]+\/)?$/.test(url),
        'Нет локального адреса Foundry.',
      );
      return shell.openExternal(url);
    }
    case 'delete':
      check(lobby?.state()?.id !== action.id, 'Сначала остановите лобби.');
      return profile.save({ rooms: profile.rooms.filter((r) => r.id !== action.id) });
    case 'rotate': {
      check(lobby?.state()?.id !== action.id, 'Сначала остановите лобби.');
      const room = find(action.id);
      check(room.privateKey, 'Только ведущий может заменить ключ.');
      return profile.put({ ...room, ...identity() });
    }
    case 'kick':
      return lobby?.kick(action.id);
    case 'retry':
      return lobby?.retryNow();
    case 'online':
      return lobby?.networkChanged();
    case 'settings':
      check(!lobby, 'Настройки можно изменить после завершения сеанса.');
      return profile.save({ prefs: validateSettings(action.prefs) });
    case 'refresh':
      config = readFoundry();
      return;
    case 'dismiss':
      notice = '';
      return;
    default:
      throw new UserError('Действие недоступно.');
  }
}
async function handle(action: Action): Promise<Reply> {
  if (action.op === 'state') return { state: state() };
  if (action.op === 'stop') {
    await stop();
    updateTray();
    return { state: state() };
  }
  if (writing) return { state: state(), error: 'Дождитесь завершения операции.' };
  writing = true;
  try {
    await perform(action);
    return { state: state() };
  } catch (e) {
    return {
      state: state(),
      needsPassword: e instanceof PasswordRequired,
      error: e instanceof UserError ? e.message : 'Операция не удалась. Проверьте сеть и доступность лобби.',
    };
  } finally {
    writing = false;
  }
}
function show() {
  if (win.isMinimized()) win.restore();
  win.show();
  win.focus();
}
function updateTray() {
  if (!tray || tray.isDestroyed()) return;
  const active = lobby?.state();
  tray.setToolTip(
    active
      ? 'RunePort · ' +
          (active.recovery ? 'Восстановление соединения' : active.own ? 'Лобби открыто' : 'Подключено')
      : 'RunePort',
  );
  tray.setContextMenu(
    Menu.buildFromTemplate([
      { label: 'Открыть RunePort', click: show },
      ...(active?.recovery
        ? [{ label: 'Повторить сейчас', enabled: !!active.recovery.nextAt, click: () => lobby?.retryNow() }]
        : []),
      { label: 'Завершить сеанс', enabled: !!active, click: () => void handle({ op: 'stop' }) },
      { type: 'separator' },
      { label: 'Выйти', click: () => app.quit() },
    ]),
  );
}
async function run() {
  await profile.load(config.port);
  Menu.setApplicationMenu(null);
  session.defaultSession.setPermissionRequestHandler((_contents, _permission, callback) => callback(false));
  session.defaultSession.setPermissionCheckHandler(() => false);
  const icon = nativeImage.createFromPath(join(root, 'assets', 'runeport.png'));
  win = new BrowserWindow({
    title: 'RunePort',
    width: 1100,
    height: 760,
    minWidth: 880,
    minHeight: 640,
    show: false,
    icon,
    backgroundColor: '#0f131a',
    titleBarStyle: 'hidden',
    titleBarOverlay: { color: '#10141b', symbolColor: '#c6cbd3', height: 36 },
    webPreferences: {
      preload: join(__dirname, 'preload.js'),
      nodeIntegration: false,
      contextIsolation: true,
      sandbox: true,
      webSecurity: true,
      webviewTag: false,
      spellcheck: false,
    },
  });
  win.webContents.setWindowOpenHandler(() => ({ action: 'deny' }));
  win.webContents.on('will-navigate', (event) => event.preventDefault());
  win.webContents.on('will-attach-webview', (event) => event.preventDefault());
  win.on('focus', () => {
    config = readFoundry();
  });
  ipcMain.handle('runeport', (event, action: Action) => {
    if (
      event.sender !== win.webContents ||
      event.senderFrame !== win.webContents.mainFrame ||
      event.senderFrame.url !== pathToFileURL(page).href
    )
      throw new Error('Access denied');
    return handle(action);
  });
  tray = new Tray(icon.resize({ width: 24, height: 24 }));
  tray.on('click', show);
  updateTray();
  win.on('close', (e) => {
    if (quitting) return;
    e.preventDefault();
    if (lobby && profile.prefs.tray) win.hide();
    else app.quit();
  });
  await win.loadFile(page);
  show();
}
if (!app.requestSingleInstanceLock()) app.quit();
else {
  app.on('second-instance', () => {
    if (win) show();
  });
  app.on('before-quit', (e) => {
    if (quitting) return;
    e.preventDefault();
    quitting = true;
    tray?.destroy();
    void stop().finally(() => app.quit());
  });
  app
    .whenReady()
    .then(run)
    .catch(() => {
      dialog.showErrorBox(
        'RunePort',
        'Не удалось запустить RunePort. Проверьте доступность зашифрованного профиля в %APPDATA%\\RunePort и целостность установки.',
      );
      app.quit();
    });
}
