'use strict';
const { contextBridge, ipcRenderer } = require('electron');

// Ошибки возвращаются значением, чтобы интерфейс получал чистый русский текст без префиксов IPC.
async function call(channel, ...args) {
  const result = await ipcRenderer.invoke(channel, ...args);
  if (!result.ok) throw new Error(result.error);
  return result.value;
}

contextBridge.exposeInMainWorld('vibegram', {
  platform: process.platform,
  getMode: () => call('app:mode'),
  quit: () => call('app:quit'),
  startHost: () => call('host:start'),
  stopHost: () => call('host:stop'),
  getHostStatus: () => call('host:status'),
  getServerAddress: () => call('host:address-get'),
  saveServerAddress: (settings) => call('host:address-save', settings),
  onHostStatus: (callback) => {
    ipcRenderer.on('host:status-changed', (_event, status) => callback(status));
  },
  resolveInvite: (invite) => call('invite:resolve', invite),
  loadKeys: () => call('e2e:load'),
  saveKeys: (data) => call('e2e:save', data),
  copyText: (text) => call('clipboard:write', text),
  getScreenSources: () => call('screen:sources'),
  selectScreenSource: (id, audio) => call('screen:select', id, audio),
  setBadge: (count) => call('badge:set', count),
  showWindow: () => call('window:show'),
  backup: () => call('backup:run'),
  watchKey: (key) => call('ptt:watch', key),
  onKeyHeld: (callback) => {
    ipcRenderer.on('ptt:state', (_event, held) => callback(held));
  },
  linkPreview: (url) => call('preview:fetch', url),
  getMail: () => call('mail:status'),
  saveMail: (settings) => call('mail:save', settings),
  getAutostart: () => call('autostart:get'),
  setAutostart: (enabled) => call('autostart:set', enabled),
  getUpdateVersion: () => call('update:version'),
  installUpdate: () => call('update:install'),
  getUpdateState: () => call('update:state'),
  saveUpdateKey: (token) => call('update:key-save', token),
  removeUpdateKey: () => call('update:key-remove'),
  checkUpdates: () => call('update:check'),
  onUpdateReady: (callback) => {
    ipcRenderer.on('update:ready', (_event, version) => callback(version));
  },
});
