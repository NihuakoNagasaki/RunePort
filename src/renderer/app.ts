const el = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;
const esc = (s: string) =>
  s.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;');
const glyphs: Record<string, string> = {
  home: 'M3 10 12 3 21 10V20H15V14H9V20H3Z',
  rooms: 'M3 4H10V11H3Z M14 4H21V11H14Z M3 15H10V21H3Z M14 15H21V21H14Z',
  settings:
    'M9 3 10 1.8H14L15 5 17 6 20 5.7 22 9 20 12 22 15 20 18.3 17 18 15 19 14 22H10L9 19 7 18 4 18.3 2 15 4 12 2 9 4 5.7 7 6 9 5Z M15.5 12A3.5 3.5 0 1 1 8.5 12 3.5 3.5 0 1 1 15.5 12',
  shield: 'M12 2 21 6 20 14Q19 19 12 22 5 19 4 14L3 6Z M8.5 12 11 14.5 16 9',
  plus: 'M12 4V20 M4 12H20',
  play: 'M6 4 20 12 6 20Z',
  arrow: 'M3 12H20 M14 6 20 12 14 18',
  sliders: 'M3 7H7 M11 7H21 M3 17H13 M17 17H21 M7 5H11V9H7Z M13 15H17V19H13Z',
  key: 'M14 13A6 6 0 1 0 11 10L2.5 18.5V22H7V19H10V17Z M16.5 7.5L16.6 7.5',
  bolt: 'M14 2 4 14H11L10 22 20 10H13Z',
  close: 'M6 6 18 18 M6 18 18 6',
  lock: 'M5 10H19V21H5Z M8 10V7A4 4 0 0 1 16 7V10 M12 14V17',
  portal: 'M3 21V11A9 9 0 0 1 21 11V21 M6 21V11A6 6 0 0 1 18 11V21 M12 9 14 13 12 17 10 13Z M2 21H22',
  clock: 'M12 3A9 9 0 1 1 3 12 9 9 0 0 1 12 3 M12 7V12L16 14',
  tcp: 'M4 3H20V10H4Z M4 14H20V21H4Z M7 6.5H8 M7 17.5H8',
  edit: 'M4 16 16.5 3.5 20.5 7.5 8 20 3 21Z M14 6 18 10',
  copy: 'M8 8H21V21H8Z M16 5V3H3V16H5',
  trash: 'M3 6H21 M9 6V3H15V6 M5 6 6 21H18L19 6 M10 10V17 M14 10V17',
  exit: 'M11 3H4V21H11 M10 12H22 M17 7 22 12 17 17',
  stop: 'M5 5H19V19H5Z',
  external: 'M13 3H21V11 M21 3 11 13 M9 5H3V21H19V15',
  refresh: 'M4 10A8.2 8.2 0 0 1 18 6L20 9 M20 4V9H15 M20 14A8.2 8.2 0 0 1 6 18L4 15 M4 20V15H9',
  person: 'M12 3A4 4 0 1 1 12 11 4 4 0 1 1 12 3 M4 21A8 7 0 0 1 20 21',
  users: 'M9 3A4 4 0 1 1 9 11 4 4 0 1 1 9 3 M2 21A7 7 0 0 1 16 21 M16 4Q22 8 16 11 M17 14Q22 15 22 21',
  more: 'M9 6 15 12 9 18',
  info: 'M12 2A10 10 0 1 1 12 22 10 10 0 1 1 12 2 M12 11V17 M12 7V7.3',
};
function icon(name: string, size = 18) {
  return `<svg width="${size}" height="${size}" aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="${glyphs[name]}"/></svg>`;
}
const button = (op: string, label: string, glyph: string, style = '', id = '') =>
  `<button type="button" class="${style}" data-do="${op}" data-id="${id}">${icon(glyph)}${label}</button>`;
const mini = (op: string, label: string, glyph: string, id = '', style = 'plain') =>
  `<button type="button" class="icon ${style}" title="${label}" aria-label="${label}" data-do="${op}" data-id="${id}">${icon(glyph)}</button>`;
const passwordInput = (hint = 'Если требуется') =>
  `<label>Пароль<input type="password" maxlength="128" name="password" autocomplete="off" placeholder="${hint}"></label>`;
const localPort = `<label>Порт на этом ПК<input type="number" min="1" max="65535" name="port" placeholder="Выбрать свободный порт автоматически"></label>`;
const portLabel = (n: number) =>
  `<label>Порт<input type="number" min="1" max="65535" name="port" required value="${n}"></label>`;
const tile = (kind: Kind) => `<div class="tile ${kind}">${icon(kind === 'tcp' ? 'tcp' : 'portal', 22)}</div>`;
const mode = (card: LobbyInfo) => (card.kind === 'tcp' ? 'TCP' : 'Foundry VTT');
const access = (locked: boolean) => (locked ? 'Ключ и пароль' : 'Вход по ключу');
const dot = `<i class="dot"></i>`;
const closeButton = mini('close', 'Закрыть', 'close');
const modal = el<HTMLDialogElement>('modal');
const waitDialog = document.createElement('dialog');
document.body.append(waitDialog);
let screenName = 'home',
  data: RuneState,
  timer: number,
  pending = false;
let confirmAction: (() => Promise<void>) | undefined;
function flash(message: string, fail = false) {
  const t = el('toast');
  window.clearTimeout(timer);
  t.textContent = message;
  t.className = fail ? 'fail' : '';
  t.hidden = false;
  timer = window.setTimeout(() => (t.hidden = true), fail ? 6500 : 3000);
}
function warn() {
  const f = data.foundry;
  return `<div class="${f.upnp === false ? 'info' : 'warn'}">${icon('shield')}<span>${f.upnp === false ? 'В настройках Foundry UPnP отключён.' : f.upnp ? 'В Foundry включён автоматический проброс порта. Отключите UPnP и перезапустите Foundry.' : 'Проверьте, что UPnP в Foundry отключён. Конфигурация не найдена в стандартной папке.'}${f.admin === false ? ' Установите пароль администратора Foundry.' : ''}</span></div>`;
}
function displayModal(title: string, html: string) {
  el('toast').hidden = true;
  modal.innerHTML = `<div class="heading"><h2>${esc(title)}</h2>${closeButton}</div>${html}`;
  if (!modal.open) modal.showModal();
}
function formDialog(title: string, op: string, fields: string, label: string, id = '', danger = false) {
  displayModal(
    title,
    `<form class="stack" id="${op}" data-id="${id}">
  ${fields}<div class="dialogerror" role="alert"></div>
  <div class="actions"><button type="button" class="plain" data-do="close">Отмена</button>
  <button class="${danger ? 'danger' : 'primary'}">${label}</button></div></form>`,
  );
}
function confirmDo(title: string, details: string, label: string, callback: () => Promise<void>) {
  confirmAction = callback;
  formDialog(title, 'confirm', `<p>${esc(details)}</p>`, label, '', true);
}
function safety() {
  displayModal(
    'Безопасность',
    `<div class="stack">
  ${warn()}
  <p>RunePort передаёт участникам трафик только выбранного порта. Подключение зашифровано, в том числе через ретранслятор. При прямой связи участники могут видеть IP друг друга.</p>
  <p>В Foundry откройте Setup → Configuration, снимите флажок Enable UPnP, сохраните настройки и перезапустите Foundry. Удалите старый проброс порта на роутере.</p>
  <p>Проверьте входящие правила брандмауэра Windows для IPv4 и IPv6. RunePort не меняет эти правила и не проверяет доступность порта из интернета.</p>
  <p>Задайте отдельные пароли администратора и игроков в Foundry. Не подключайте к лобби службы, которые доверяют любому локальному подключению.</p>
  <p>Отправляйте ключ только своим игрокам. При утечке остановите лобби и замените ключ. Используйте отдельный пароль для каждого лобби.</p>
  <button type="button" data-do="close">Понятно</button></div>`,
  );
}
function createForm(card?: LobbyCard) {
  const f = data.foundry;
  const tcp = card?.kind === 'tcp';
  formDialog(
    card ? 'Настроить лобби' : 'Создать лобби',
    'host',
    `<label>Название<input name="name" maxlength="48" required value="${esc(card?.name ?? 'Foundry VTT')}" autofocus></label>
  <div class="pair"><label>Сервис<select name="kind" id="kind"><option value="foundry">Foundry VTT</option>
  <option value="tcp" ${tcp ? 'selected' : ''}>Другой TCP-порт</option></select></label>
  ${portLabel(card?.port ?? data.prefs.foundryPort)}</div>
  ${passwordInput(card?.locked ? 'Оставить прежний пароль' : 'Необязательно, от 6 символов')}
  ${card?.locked ? '<label class="check"><input type="checkbox" name="clear">Убрать пароль</label>' : ''}
  <div id="foundry-extra" class="stack" ${tcp ? 'hidden' : ''}>
    <details><summary>Параметры Foundry</summary>
      <div class="stack"><label>Префикс пути<input name="prefix" maxlength="64" value="${esc(card?.prefix ?? f.prefix)}" placeholder="Без префикса"></label>
      <label class="check"><input type="checkbox" name="secure" ${(card?.secure ?? f.secure) ? 'checked' : ''}>Сервер использует HTTPS</label><p>Для защиты Setup режим Foundry поддерживает только локальный HTTP. Туннель между участниками шифруется.</p></div>
    </details>${warn()}
  </div>
  <div id="tcp-extra" class="warn" ${!tcp ? 'hidden' : ''}>${icon('info')} Участники получат доступ к этому сервису как с вашего ПК. Выбирайте только доверенный игровой сервер.</div>
  ${card ? '<p>Прежний ключ останется действительным.</p>' : ''}`,
    card ? 'Сохранить и запустить' : 'Создать и запустить',
    card?.id,
  );
  el<HTMLSelectElement>('kind').onchange = () => {
    const other = el<HTMLSelectElement>('kind').value === 'tcp';
    el('foundry-extra').hidden = other;
    el('tcp-extra').hidden = !other;
    const name = modal.querySelector<HTMLInputElement>('[name=name]')!;
    if (other && name.value === 'Foundry VTT') name.value = 'Мой сервер';
    if (!other && name.value === 'Мой сервер') name.value = 'Foundry VTT';
  };
}
function joinForm(card?: LobbyCard) {
  formDialog(
    card?.name ?? 'Войти по ключу',
    'join-modal',
    `${card ? `<p>${mode(card)} · ${access(card.locked)}</p>` : '<label>Ключ лобби<input name="invite" placeholder="RP1-…" required autofocus maxlength="256"></label>'}
  ${passwordInput()}${localPort}<p>Подключайтесь только к знакомым ведущим.</p>`,
    'Подключиться',
    card?.id,
  );
}
function lobbyList(cards: LobbyCard[]) {
  if (!cards.length)
    return `<div class="empty">${icon('portal', 27)}<p>Здесь появятся лобби, которые вы создадите или посетите</p></div>`;
  return `<div class="list">${cards
    .map((c) => {
      const live = data.session?.id === c.id;
      const buttons = live
        ? button('active', 'К сеансу', 'arrow', '', c.id)
        : (data.session
            ? ''
            : button(c.own ? 'resume' : 'saved', c.own ? 'Запустить' : 'Войти', 'play', '', c.id)) +
          (c.own
            ? mini('edit', 'Настроить', 'sliders', c.id) + mini('rotate', 'Заменить ключ', 'refresh', c.id)
            : '') +
          mini('delete', 'Удалить из списка', 'trash', c.id);
      return `<div class="item panel">${tile(c.kind)}<div class="name"><b>${esc(c.name)}</b>
    <div class="meta">${icon(c.locked ? 'lock' : 'key', 14)}<small>${c.own ? 'Ведущий' : 'Гость'} · ${mode(c)} · ${c.port}</small></div></div>
    <div class="actions">${c.own ? mini('copy', 'Скопировать ключ', 'copy', c.id) : ''}${buttons}</div></div>`;
    })
    .join('')}</div>`;
}
function quickRoom() {
  return data.cards.find(
    (c) => c.own && c.kind === 'foundry' && c.name === 'Foundry VTT' && c.port === data.prefs.foundryPort,
  );
}
function home() {
  const quick = quickRoom();
  if (data.session)
    return `<section class="hero"><div>
   <div class="eyebrow">${icon('bolt', 15)} Сеанс активен</div>
   <h2>RunePort</h2><p>Для нового подключения завершите текущий сеанс.</p>
   <div class="actions">${button('active', 'К текущему сеансу', 'arrow', 'primary')}</div>
   </div></section><br><div class="heading"><h2>Недавние лобби</h2></div>
   ${lobbyList(data.cards.slice(0, 3))}`;
  return `<section class="hero"><div>
   <div class="eyebrow">${icon('bolt', 15)} Быстрый запуск</div>
   <h2>Foundry VTT</h2>
   <div class="meta">TCP ${data.prefs.foundryPort} ${dot} ${icon(quick?.locked ? 'lock' : 'key', 15)} ${access(!!quick?.locked)}</div>
   <div class="actions">${button('quick', 'Открыть лобби', 'play', 'primary')}${mini('quickOptions', 'Настроить лобби Foundry', 'sliders', '', '')}</div>
  </div></section>
  ${data.foundry.upnp === true ? `<div class="warn upnp">${icon('info')}<span>В Foundry включён UPnP. Роутер может открыть порт ${data.foundry.port} для всех.</span><button class="link" data-do="safety">Как отключить</button></div>` : ''}
  <section class="panel join"><h2>${icon('key', 21)} Войти по ключу</h2>
   <form id="join-home" class="formrow"><label>Ключ лобби<input name="invite" required maxlength="256" placeholder="Вставьте ключ RP1-…" autocomplete="off" spellcheck="false"></label>
    ${passwordInput()}<button>Подключиться ${icon('arrow')}</button></form>
  </section>
  <div class="heading"><h2>Недавние лобби</h2>${data.cards.length ? '<button class="link" data-do="rooms">Все лобби ' + icon('more', 15) + '</button>' : ''}</div>
  ${lobbyList(data.cards.slice(0, 3))}`;
}

function countdown(retry: RecoveryState) {
  const now = Date.now();
  const left = Math.max(0, Math.ceil((retry.expiresAt - now) / 1000));
  const seconds = Math.max(0, Math.ceil((retry.nextAt - now) / 1000));
  const progress =
    retry.nextAt >= retry.expiresAt
      ? 'Можно повторить вручную'
      : retry.nextAt && seconds
        ? 'Следующая попытка через ' + seconds + ' с'
        : 'Попытка №' + (retry.attempt + (retry.nextAt ? 1 : 0));
  return progress + ' · Осталось ' + Math.floor(left / 60) + ':' + String(left % 60).padStart(2, '0');
}
function recoveryPanel(retry: RecoveryState, own: boolean) {
  return `<div class="recovery">
    <div class="row"><span class="recovery-icon">${icon('refresh', 21)}</span>
     <div><h3>${own ? 'Восстанавливаем доступ к лобби' : 'Восстанавливаем соединение'}</h3>
     <p id="countdown">${countdown(retry)}</p></div></div>
    <p>${own ? 'Ключ лобби сохраняется. Игроки с RunePort 1.1 и новее могут подключиться повторно автоматически.' : 'Локальный порт сохранён. Оставьте вкладку Foundry открытой.'}</p>
    <div class="actions">
      <button type="button" data-do="retry" ${retry.nextAt ? '' : 'disabled'}>${icon('refresh')}Повторить сейчас</button>
      ${button('stop', 'Отмена', 'close', 'plain')}
    </div></div>`;
}
function active() {
  const s = data.session,
    c = data.cards.find((c) => c.id === s?.id);
  if (!s || !c) return '';
  const checking = !s.own && s.members[0]?.path === 'waiting';
  return `<div class="stack">
  <section class="panel box stack session">
   <div class="heading"><span class="liveflag ${s.reachable && !checking ? '' : 'waiting'}">${s.recovery ? (s.own ? 'Связь с сетью iroh потеряна' : 'Соединение потеряно') : s.own ? (s.reachable ? 'Лобби открыто' : 'Ожидание сети iroh…') : checking ? 'Проверяем соединение…' : 'Подключено'}</span>
   ${s.recovery ? '' : button('stop', s.own ? 'Остановить' : 'Выйти', s.own ? 'stop' : 'exit', 'danger')}</div>
   ${s.recovery ? recoveryPanel(s.recovery, s.own) : ''}
   <div class="row">${tile(c.kind)}<div><h2>${esc(c.name)}</h2>
    <div class="meta">${mode(c)} ${dot} ${icon(c.locked ? 'lock' : 'key', 15)} ${access(c.locked)}</div></div></div>
   <div><small>${s.own ? 'Сервер на этом ПК' : 'Адрес на этом ПК'}</small>
    <span class="endpoint">${esc(s.url || '127.0.0.1:' + s.localPort)}</span></div>
   <div class="actions" ${s.recovery ? 'hidden' : ''}>
    ${s.own ? button('copy', 'Скопировать ключ', 'copy', 'primary', c.id) : ''}
    ${s.url ? button('open', 'Открыть Foundry', 'external', s.own ? '' : 'primary') : ''}
   </div>
   ${s.own && !s.recovery ? '<p>Отправьте ключ игрокам. ' + (c.locked ? 'Передайте пароль отдельно.' : 'Войти может любой, у кого есть ключ.') + '</p>' : ''}
   ${!s.reachable && !s.recovery ? '<p>Подключение может занять до минуты. Если статус не меняется, проверьте интернет и адрес ретранслятора.</p>' : ''}
   ${data.prefs.tray ? '<p>При закрытии окна сеанс продолжится в трее.</p>' : ''}
  </section>
  ${s.own && c.kind === 'foundry' && (data.foundry.upnp !== false || data.foundry.admin === false) ? warn() : ''}
  <section ${s.recovery && !s.own ? 'hidden' : ''}><div class="heading"><h2>${s.own ? 'Игроки · ' + s.members.length : 'Ведущий'}</h2></div>
  <div class="list">${
    s.members
      .map(
        (m) => `<div class="item panel">
   <div class="tile">${icon('person', 20)}</div><div class="name"><b>${esc(m.name)}</b><small>${m.id.slice(0, 10)}</small></div>
   <span class="${m.path === 'waiting' ? 'accent' : 'online'}">${m.path === 'direct' ? 'Напрямую' : m.path === 'relay' ? 'Через ретранслятор' : 'Проверка связи'}${m.latency ? ' · ' + m.latency + ' мс' : ''}</span>
   ${s.own ? button('kick', 'Отключить', 'exit', 'plain', m.id) : ''}</div>`,
      )
      .join('') || `<div class="empty">${icon('users', 23)}<p>Пока никто не подключился</p></div>`
  }</div>
  </section>
 </div>`;
}
function settings() {
  const p = data.prefs;
  return `<form id="preferences" class="panel box settings stack">
  <h2>Профиль</h2>
  ${data.session ? '<p>Завершите сеанс, чтобы изменить настройки.</p>' : ''}
  <div class="pair"><label>Имя в лобби<input name="user" required maxlength="48" value="${esc(p.user)}"></label>
   <label>Порт Foundry по умолчанию<input name="port" type="number" min="1" max="65535" required value="${p.foundryPort}"></label></div>
  <label class="check"><input type="checkbox" name="tray" ${p.tray ? 'checked' : ''}>При закрытии окна оставлять активный сеанс в трее</label>
  <hr><h2>Безопасность и сеть</h2>
  ${warn()}
  <div class="actions">${button('safety', 'Как защитить сервер', 'shield', 'link')}${button('refresh', 'Проверить настройки Foundry', 'refresh', 'plain')}</div>
  <details ${p.relay ? 'open' : ''}><summary>Свой ретранслятор iroh</summary><div class="stack">
    <label>Адрес HTTPS<input type="url" name="relay" maxlength="511" placeholder="По умолчанию — публичные узлы iroh" value="${esc(p.relay)}"></label>
    <p>Если используете свой сервер, укажите одинаковый адрес у ведущего и игроков. Для возврата к публичным узлам очистите поле.</p>
   </div></details>
  <hr><p>Профиль и ключи защищены учётной записью Windows. RunePort 1.2.0 · x64</p>
  <div class="actions"><button class="primary" ${data.session ? 'disabled' : ''}>Сохранить</button></div></form>`;
}
function render() {
  const s = data.session;
  if (!s && screenName === 'active') screenName = 'home';
  const pages: Record<string, string> = {
    home: 'Главная',
    rooms: 'Мои лобби',
    settings: 'Настройки',
    active: 'Текущий сеанс',
  };
  el('nav').innerHTML = ['home', 'rooms', ...(s ? ['active'] : []), 'settings']
    .map((key) =>
      button(
        key,
        pages[key],
        key === 'active' ? 'portal' : key,
        screenName === key ? 'selected' : key === 'active' ? 'live' : '',
      ),
    )
    .join('');
  el('safety').innerHTML = icon('shield') + 'Безопасность';
  const user = data.prefs.user;
  el('me').innerHTML =
    `<span class="initial">${esc(Array.from(user)[0].toUpperCase())}</span><span>${esc(user)}<small>Мой профиль</small></span>${icon('edit', 15)}`;
  const title = `<header><h1>${pages[screenName]}</h1>
   ${!s && screenName !== 'settings' ? button('new', 'Создать лобби', 'plus') : ''}</header>`;
  const body =
    screenName === 'settings'
      ? settings()
      : screenName === 'active'
        ? active()
        : screenName === 'rooms'
          ? `<div class="heading"><h2>Сохранённые · ${data.cards.length}</h2>${!s ? button('join', 'Войти по ключу', 'key', 'link') : ''}</div>${lobbyList(data.cards)}`
          : home();
  el('page').innerHTML =
    `<div>${title}${data.notice ? `<div class="notice info">${icon('info')}${esc(data.notice)}${mini('dismiss', 'Скрыть', 'close')}</div>` : ''}${body}</div>`;
}
function viewState(s: RuneState) {
  return JSON.stringify([s.session, s.notice, s.cards, s.foundry]);
}
async function runAction(action: Action, success = '', go?: string) {
  if (pending) return;
  pending = true;
  const working = ['host', 'resume', 'join'].includes(action.op);
  if (working) {
    waitDialog.innerHTML = `<div class="stack center"><div class="spinner"></div><h2>${action.op === 'join' ? 'Подключение к ведущему…' : 'Запуск лобби…'}</h2>
    <p>${action.op === 'join' ? 'Ожидаем ответа лобби. Это может занять больше минуты.' : 'Проверяем локальный сервер.'}</p>${button('cancel', 'Отменить', 'close', 'plain')}</div>`;
    waitDialog.showModal();
  }
  try {
    const result = await window.rune.send(action);
    data = result.state;
    if (result.error) {
      waitDialog.close();
      const err = modal.querySelector<HTMLElement>('.dialogerror');
      if (modal.open && err) err.textContent = result.error;
      else flash(result.error, true);
      if (result.needsPassword) {
        const input = (modal.open ? modal : el('page')).querySelector<HTMLInputElement>('[name=password]');
        input?.focus();
        input?.select();
      }
      return;
    }
    modal.close();
    if (go) screenName = go;
    if (action.op !== 'copy' && action.op !== 'open') {
      render();
      if (go) el('page').scrollTop = 0;
    }
    if (success) flash(success);
  } catch {
    flash('Не удалось выполнить действие. Перезапустите RunePort.', true);
  } finally {
    waitDialog.close();
    pending = false;
  }
}
async function cancelStart() {
  await window.rune.send({ op: 'stop' });
}
waitDialog.oncancel = (e) => {
  e.preventDefault();
  void cancelStart();
};
document.addEventListener('click', (event) => {
  const target = (event.target as Element).closest<HTMLButtonElement>('[data-do]');
  if (!target) return;
  const op = target.dataset.do!,
    id = target.dataset.id ?? '';
  if (op === 'cancel') {
    void cancelStart();
    return;
  }
  if (pending) return;
  const card = data.cards.find((c) => c.id === id);
  switch (op) {
    case 'home':
    case 'active':
    case 'rooms':
    case 'settings':
      screenName = op;
      render();
      el('page').scrollTop = 0;
      break;
    case 'close':
      modal.close();
      break;
    case 'new':
      createForm();
      break;
    case 'edit':
      createForm(card);
      break;
    case 'quickOptions':
      createForm(quickRoom());
      break;
    case 'safety':
      safety();
      break;
    case 'saved':
      joinForm(card);
      break;
    case 'join':
      joinForm();
      break;
    case 'quick': {
      const c = quickRoom();
      if (c) void runAction({ op: 'resume', id: c.id }, '', 'active');
      else
        void runAction(
          {
            op: 'host',
            lobby: {
              name: 'Foundry VTT',
              port: data.prefs.foundryPort,
              kind: 'foundry',
              password: '',
              secure: data.foundry.secure,
              prefix: data.foundry.prefix,
            },
          },
          '',
          'active',
        );
      break;
    }
    case 'resume':
      void runAction({ op, id }, '', 'active');
      break;
    case 'copy':
      void runAction({ op, id }, 'Ключ скопирован');
      break;
    case 'dismiss':
    case 'open':
    case 'retry':
      void runAction({ op });
      break;
    case 'refresh':
      void runAction({ op }, 'Настройки Foundry проверены');
      break;
    case 'stop':
      if (data.session?.own && data.session.members.length)
        confirmDo(
          'Остановить лобби?',
          'Подключённые игроки потеряют доступ. Профиль и ключ сохранятся.',
          'Остановить',
          () => runAction({ op: 'stop' }, '', 'home'),
        );
      else void runAction({ op }, '', 'home');
      break;
    case 'kick':
      confirmDo(
        'Отключить игрока?',
        'Автоматический вход прекратится. Игрок сможет войти вручную по ключу.',
        'Отключить',
        () => runAction({ op, id }),
      );
      break;
    case 'rotate':
      confirmDo(
        'Заменить ключ?',
        'Старые приглашения перестанут работать. Передайте игрокам новый ключ.',
        'Заменить',
        () => runAction({ op, id }, 'Ключ заменён'),
      );
      break;
    case 'delete':
      confirmDo(
        'Удалить лобби?',
        card?.own
          ? 'Профиль и ключ будут удалены без возможности восстановления.'
          : 'Лобби исчезнет из списка на этом ПК.',
        'Удалить',
        () => runAction({ op, id }, 'Лобби удалено'),
      );
      break;
  }
});
document.addEventListener('submit', (e) => {
  e.preventDefault();
  const form = e.target as HTMLFormElement,
    values = new FormData(form);
  const get = (name: string) => String(values.get(name) ?? '').trim();
  const port = Number(get('port')),
    password = String(values.get('password') ?? ''),
    id = form.dataset.id || undefined;
  switch (form.id) {
    case 'host':
      void runAction(
        {
          op: 'host',
          lobby: {
            id,
            name: get('name'),
            kind: get('kind') as Kind,
            port,
            password,
            clearPassword: values.has('clear'),
            secure: values.has('secure'),
            prefix: get('prefix'),
          },
        },
        '',
        'active',
      );
      break;
    case 'join-modal':
    case 'join-home':
      void runAction({ op: 'join', invite: get('invite'), saved: id, password, port }, '', 'active');
      break;
    case 'preferences':
      void runAction(
        {
          op: 'settings',
          prefs: { user: get('user'), foundryPort: port, tray: values.has('tray'), relay: get('relay') },
        },
        'Настройки сохранены',
      );
      break;
    case 'confirm':
      void confirmAction?.();
      break;
  }
});
modal.addEventListener('close', () => {
  if (!modal.open) modal.replaceChildren();
});
async function update() {
  if (pending) return;
  const next = (await window.rune.send({ op: 'state' })).state;
  if (pending) return;
  const prev = data ? viewState(data) : '';
  const sessionEnded = !!data?.session && !next.session;
  const restored = data?.session?.recovery && next.session?.reachable && !next.session.recovery;
  data = next;
  if (restored)
    flash(
      next.session?.own
        ? 'Лобби снова доступно'
        : 'Связь восстановлена. Если игра не отвечает, обновите вкладку Foundry.',
    );
  if (prev !== viewState(data) && (screenName !== 'settings' || !prev || sessionEnded)) render();
  const clock = el('countdown');
  if (clock && data.session?.recovery) clock.textContent = countdown(data.session.recovery);
}
void update().then(() => window.setInterval(() => void update(), 500));
