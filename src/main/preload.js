'use strict';
const { contextBridge, ipcRenderer } = require('electron');

// Ошибки возвращаются значением, чтобы интерфейс получал чистый русский текст без префиксов IPC.
async function call(channel, ...args) {
  const result = await ipcRenderer.invoke(channel, ...args);
  if (!result.ok) throw new Error(result.error);
  return result.value;
}

contextBridge.exposeInMainWorld('vibegram', {
  getMode: () => call('app:mode'),
  quit: () => call('app:quit'),
  startHost: () => call('host:start'),
  stopHost: () => call('host:stop'),
  getHostStatus: () => call('host:status'),
  onHostStatus: (callback) => {
    ipcRenderer.on('host:status-changed', (_event, status) => callback(status));
  },
  resolveInvite: (invite) => call('invite:resolve', invite),
  copyText: (text) => call('clipboard:write', text),
  getScreenSources: () => call('screen:sources'),
  selectScreenSource: (id, audio) => call('screen:select', id, audio),
  setBadge: (count) => call('badge:set', count),
  showWindow: () => call('window:show'),
});
