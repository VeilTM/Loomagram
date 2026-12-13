'use strict';

/* Запускает ptt.exe (см. ptt.cs) на время звонка и передаёт «зажата / отпущена». */

const { spawn } = require('node:child_process');
const fs = require('node:fs');

function createPtt({ file, onChange }) {
  let child = null;

  function stop() {
    if (!child) return;
    const old = child;
    child = null;
    old.stdout.removeAllListeners('data');
    old.stdin.end();
    old.kill();
    onChange(false);
  }

  /** key — код клавиши Windows или null. -> следит ли программа за клавишей. */
  function watch(key) {
    stop();
    if (!Number.isInteger(key) || key < 1 || key > 254 || !fs.existsSync(file)) return false;
    child = spawn(file, [String(key)], { stdio: ['pipe', 'pipe', 'ignore'], windowsHide: true });
    const own = child;
    child.on('error', () => { if (child === own) child = null; });
    child.on('exit', () => { if (child === own) child = null; });
    child.stdin.on('error', () => {});
    child.stdout.on('data', (chunk) => {
      const lines = String(chunk).trim().split(/\s+/);
      onChange(lines[lines.length - 1] === '1');
    });
    return true;
  }

  return { watch };
}

module.exports = { createPtt };
