import { contextBridge, ipcRenderer } from 'electron';

contextBridge.exposeInMainWorld('rune', {
  send: (action: Action): Promise<Reply> => ipcRenderer.invoke('runeport', action),
});

// Windows can report connectivity before the relay is reachable. This is only
// a hint to the main process, never proof that a session has recovered.
window.addEventListener('online', () => {
  void ipcRenderer.invoke('runeport', { op: 'online' }).catch(() => {});
});
