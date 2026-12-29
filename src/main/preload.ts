import { contextBridge, ipcRenderer } from 'electron';

contextBridge.exposeInMainWorld('rune', {
  send: (action: Action): Promise<Reply> => ipcRenderer.invoke('runeport', action),
});
