import { _electron as electron, type ElectronApplication } from 'playwright-core';
import assert from 'node:assert/strict';
import { once } from 'node:events';
import http from 'node:http';
import { join } from 'node:path';
import { mkdtempSync, mkdirSync, readFileSync } from 'node:fs';
import { Lobby } from '../src/main/network/lobby';
import { deadline } from '../src/main/network/tunnel';
import { makeRoom } from '../src/main/security';

const root = process.cwd();
const cache = join(root, '.cache');
mkdirSync(cache, { recursive: true });
const folder = mkdtempSync(join(cache, 'test-'));
let profile = join(folder, 'profile');
const packaged = process.argv.includes('--packaged');
let desktop: ElectronApplication | undefined;
const service = http.createServer((req, res) => {
  if (req.url === '/') {
    res.writeHead(302, { location: '/join' });
    res.end();
  } else res.end('Foundry Virtual Tabletop — RunePort test');
});
let leader: ElectronApplication | undefined;

async function launch() {
  desktop = await electron.launch({
    executablePath: packaged ? join(root, 'dist', 'win-unpacked', 'RunePort.exe') : require('electron'),
    args: [...(packaged ? [] : ['.']), '--user-data-dir=' + profile],
    timeout: 18000,
  });
  const dir = await desktop.evaluate(({ app }) => app.getPath('userData'));
  assert.equal(dir.toLowerCase(), profile.toLowerCase());
  const page = await desktop.firstWindow({ timeout: 15000 });
  page.setDefaultTimeout(7500);
  page.on('pageerror', (err) => console.error(err.message));
  page.on('console', (msg) => {
    if (msg.type() === 'error') console.error(msg.text());
  });
  await page.waitForSelector('button[data-do="quick"]');
  return page;
}

async function testDesktop() {
  service.listen(0, '127.0.0.1');
  await once(service, 'listening');
  const addr = service.address();
  assert.ok(addr && typeof addr !== 'string');
  let page = await launch();
  const shot = (name: string) => page.screenshot({ path: join(cache, name + '.png') });
  if (process.argv.includes('--recover')) {
    const host = new Lobby('Ведущий', {}, () => {});
    const password = 'Пароль тестового сеанса';
    const room = await makeRoom({
      name: 'Дорога к перевалу',
      kind: 'foundry',
      secure: false,
      port: addr.port,
      prefix: '',
      password,
    });
    try {
      await host.host(room);
      await deadline(host['ep']!.online(), 50000, 'Сеть iroh недоступна');
      await page.fill('#join-home [name=invite]', room.invite);
      await page.fill('#join-home [name=password]', password);
      await page.click('#join-home button');
      await page.waitForSelector('.endpoint, #toast.fail:not([hidden])', { timeout: 155000 });
      assert.ok(await page.locator('.endpoint').isVisible(), await page.locator('#toast').innerText());
      const url = await page.locator('.endpoint').innerText();
      const member = host.state()!.members[0].id;
      console.log('Initial protected session established');
      const drop = async () => {
        const peer = host['peers'].get(member)!;
        console.log('Simulating a lost connection', new Date().toISOString());
        peer.conn.close(0n, Buffer.from('test outage'));
        await page.waitForSelector('.recovery', { timeout: 95000 });
        console.log('Guest is recovering', new Date().toISOString());
      };
      await drop();
      await shot('recovery');
      await page.waitForSelector('.liveflag:not(.waiting)', { timeout: 305000 });
      assert.equal(await page.locator('.endpoint').innerText(), url);
      assert.equal(host.state()!.members[0].id, member);
      const response = await fetch('http://127.0.0.1:' + new URL(url).port);
      assert.ok((await response.text()).includes('RunePort test'));
      console.log('Session recovered on original guest port with the same peer identity.');
      await drop();
      await page.click('.recovery [data-do=stop]');
      await page.waitForSelector('.hero');
      await page.waitForTimeout(1500);
      assert.equal(host.state()!.members.length, 0);
      console.log('Desktop cancellation OK');
    } finally {
      await host.close();
    }
    return;
  }
  await shot('home');
  await desktop!.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].setSize(880, 640));
  await page.waitForFunction(() => window.innerWidth <= 880);
  await shot('compact');
  assert.ok(
    await page.evaluate(
      () =>
        document.documentElement.scrollWidth === window.innerWidth &&
        document.getElementById('page')!.scrollWidth === document.getElementById('page')!.clientWidth,
    ),
  );
  await desktop!.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].setSize(1100, 760));
  await page.fill('#join-home [name=invite]', 'RP1-wrong');
  await page.click('#join-home button');
  await page.waitForSelector('#toast.fail:not([hidden])');
  await page.click('[data-do="settings"]');
  await page.waitForSelector('#toast', { state: 'hidden', timeout: 8500 });
  await page.fill('input[name="user"]', 'Ведущий');
  await page.fill('input[name="port"]', String(addr.port));
  await page.click('#preferences button.primary');
  await page.waitForSelector('#toast:not([hidden])');
  await page.click('[data-do="home"]');
  await page.click('[data-do="quickOptions"]');
  await page.fill('dialog input[name="password"]', 'Тестовый пароль');
  await shot('create');
  await page.click('#host button.primary');
  await page.waitForSelector('.session');
  await shot('session');
  await page.click('[data-do="stop"]');
  await page.waitForSelector('.hero');
  await page.click('[data-do="rooms"]');
  await page.waitForSelector('[data-do="rotate"]');
  await shot('rooms');
  const readTestInvite = async () =>
    desktop!.evaluate(
      async ({ safeStorage }, encoded) => {
        const data = await safeStorage.decryptStringAsync(Buffer.from(encoded, 'base64'));
        return JSON.parse(data.result).rooms[0].invite as string;
      },
      readFileSync(join(profile, 'profile.dat')).toString('base64'),
    );
  const firstInvite = await readTestInvite();
  assert.ok(!readFileSync(join(profile, 'profile.dat')).includes(firstInvite));
  await desktop!.close();
  page = await launch();
  assert.equal(firstInvite, await readTestInvite());
  await page.click('[data-do="quick"]');
  await page.waitForSelector('.session');
  if (process.argv.includes('--network')) {
    await page.waitForSelector('.liveflag:not(.waiting)', { timeout: 50000 });
    leader = desktop;
    const previous = profile;
    profile = join(folder, 'guest');
    const guest = await launch();
    console.log('Joining from a second Windows instance');
    await guest.fill('#join-home input[name="invite"]', firstInvite);
    await guest.fill('#join-home input[name="password"]', 'Тестовый пароль');
    await guest.click('#join-home button');
    await guest.waitForSelector('.endpoint', { timeout: 155000 });
    const url = await guest.locator('.endpoint').innerText();
    assert.match(url, /^http:\/\/rp-[a-f0-9]{24}\.localhost:\d+\/$/);
    const body = await desktop!.evaluate(async ({ BrowserWindow }, address) => {
      const browser = new BrowserWindow({ show: false });
      try {
        await browser.loadURL(address);
        return (await browser.webContents.executeJavaScript('document.body.innerText')) as string;
      } finally {
        browser.destroy();
      }
    }, url);
    assert.ok(body.includes('RunePort test'));
    await guest.screenshot({ path: join(cache, 'guest.png') });
    await page.waitForSelector('button[data-do="kick"]');
    await shot('connected');
    console.log('Online desktop join, local browser address, HTTP and participant list OK');
    await page.click('[data-do="kick"]');
    await page.click('#confirm button.danger');
    await page.waitForSelector('[data-do="kick"]', { state: 'detached' });
    await guest.waitForSelector('.hero', { timeout: 45000 });
    assert.match(await guest.locator('.notice').innerText(), /отключил/);
    await desktop!.close();
    desktop = leader;
    leader = undefined;
    profile = previous;
  }
  await page.click('[data-do="stop"]');
  await page.waitForSelector('.hero');
  await page.click('[data-do="rooms"]');
  await page.click('[data-do="rotate"]');
  await page.click('#confirm button.danger');
  await page.waitForSelector('#modal', { state: 'hidden' });
  assert.notEqual(await readTestInvite(), firstInvite);
  await page.click('[data-do="delete"]');
  await page.click('#confirm button.danger');
  await page.waitForSelector('.empty');
  console.log('Desktop launch, encrypted profile, lobby, restart, key rotation and removal OK');
}
testDesktop()
  .catch(async (err) => {
    console.error(err);
    await desktop
      ?.windows()[0]
      ?.screenshot({ path: join(cache, 'failure.png') })
      .catch(() => {});
    process.exitCode = 1;
  })
  .finally(async () => {
    await leader?.close().catch(() => {});
    service.close();
    await desktop?.close().catch(() => {});
  });
