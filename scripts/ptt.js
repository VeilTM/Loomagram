'use strict';

/* Собирает build/ptt.exe из src/main/ptt.cs компилятором, который уже есть в Windows. */

const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');

const ROOT = path.join(__dirname, '..');

function buildPtt() {
  const csc = path.join(process.env.WINDIR || 'C:\\Windows', 'Microsoft.NET', 'Framework64', 'v4.0.30319', 'csc.exe');
  const out = path.join(ROOT, 'build', 'ptt.exe');
  fs.mkdirSync(path.dirname(out), { recursive: true });
  execFileSync(csc, ['/nologo', '/optimize+', '/target:exe', `/out:${out}`, path.join(ROOT, 'src', 'main', 'ptt.cs')], { stdio: 'inherit' });
  return out;
}

module.exports = { buildPtt };
if (require.main === module) console.log(buildPtt());
