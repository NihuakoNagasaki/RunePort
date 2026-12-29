import { safeStorage } from 'electron';
import { randomInt } from 'node:crypto';
import { readFile, rename, writeFile } from 'node:fs/promises';
import { Room, UserError } from './security';

export interface Profile {
  prefs: Preferences;
  rooms: Room[];
}
export class Storage {
  private profile!: Profile;
  constructor(private readonly file: string) {}
  async load(port: number) {
    if (!(await safeStorage.isAsyncEncryptionAvailable())) throw new Error('Windows encryption unavailable');
    try {
      const sealed = await readFile(this.file);
      const data = await safeStorage.decryptStringAsync(sealed);
      this.profile = JSON.parse(data.result);
      if (!this.profile?.prefs || !Array.isArray(this.profile.rooms)) throw new Error('Invalid data');
      if (data.shouldReEncrypt) await this.save(this.profile);
    } catch (e) {
      if ((e as NodeJS.ErrnoException).code !== 'ENOENT') throw e;
      await this.save({
        rooms: [],
        prefs: { user: 'Игрок ' + randomInt(100, 1000), foundryPort: port, relay: '', tray: true },
      });
    }
  }
  get rooms() {
    return this.profile.rooms;
  }
  get prefs() {
    return this.profile.prefs;
  }
  async put(room: Room) {
    await this.save({ rooms: [room, ...this.rooms.filter((r) => r.id !== room.id)] });
  }
  async save(change: Partial<Profile>) {
    const next = { ...this.profile, ...change };
    try {
      const sealed = await safeStorage.encryptStringAsync(JSON.stringify(next));
      await writeFile(this.file + '.tmp', sealed, { flush: true });
      await rename(this.file + '.tmp', this.file);
      this.profile = next;
    } catch {
      throw new UserError('Не удалось защитить и сохранить профиль. Проверьте права на папку RunePort.');
    }
  }
}
