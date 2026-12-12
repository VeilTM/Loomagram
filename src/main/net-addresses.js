'use strict';
const os = require('node:os');

// Виртуальные адаптеры, по которым друг всё равно не достучится.
const VIRTUAL = /vethernet|wsl|virtualbox|vmware|docker|hyper-v|loopback|-tun\b/i;

function isPrivate(ip) {
  return /^10\./.test(ip) || /^192\.168\./.test(ip) || /^172\.(1[6-9]|2\d|3[01])\./.test(ip);
}

function isCgnat(ip) {
  return /^100\.(6[4-9]|[7-9]\d|1[01]\d|12[0-7])\./.test(ip);
}

function localAddresses(port, interfaces = os.networkInterfaces()) {
  const result = [];
  for (const [name, list] of Object.entries(interfaces)) {
    if (VIRTUAL.test(name)) continue;
    for (const item of list || []) {
      if (item.internal || item.family !== 'IPv4') continue;
      let via = null;
      if (/tailscale/i.test(name) || isCgnat(item.address)) via = 'tailscale';
      // Radmin VPN раздаёт адреса 26.x.x.x — это такая же «локальная сеть» с другом.
      else if (/radmin/i.test(name) || isPrivate(item.address)) via = 'lan';
      if (via) result.push({ url: `http://${item.address}:${port}`, via });
    }
  }
  return result;
}

module.exports = { localAddresses };
