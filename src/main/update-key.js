'use strict';
/* Ключ, с которым сервер скачивает свои обновления из приватного репозитория.
   Вводит его владелец на серверном компьютере; на диске он лежит только зашифрованным. */

const fs = require('node:fs');

const REPO = { owner: 'VeilTM', repo: 'loomagram-server' };
const LATEST = `https://api.github.com/repos/${REPO.owner}/${REPO.repo}/releases/latest`;
const SHAPE = /^(github_pat_|ghp_)[A-Za-z0-9_]{20,}$/;

function createUpdateKey({ file, encrypt, decrypt, fetch = globalThis.fetch }) {
  function read() {
    try {
      return decrypt(Buffer.from(JSON.parse(fs.readFileSync(file, 'utf8')).token, 'base64'));
    } catch {
      return null;
    }
  }

  async function save(value) {
    const token = String(value ?? '').trim();
    if (!SHAPE.test(token)) throw new Error('Это не похоже на ключ GitHub: он начинается с github_pat_ или ghp_');
    let response;
    try {
      response = await fetch(LATEST, {
        headers: { Authorization: `Bearer ${token}`, Accept: 'application/vnd.github+json', 'User-Agent': 'Vibegram' },
      });
    } catch {
      throw new Error('Не удалось связаться с GitHub. Проверьте интернет на этом компьютере');
    }
    if (response.status === 401) throw new Error('GitHub не принял этот ключ');
    if (!response.ok) throw new Error('Ключ не видит репозиторий loomagram-server: дайте ему на этот репозиторий право Contents: Read');
    fs.writeFileSync(file, JSON.stringify({ token: encrypt(token).toString('base64') }));
  }

  return { read, save, remove: () => fs.rmSync(file, { force: true }) };
}

module.exports = { createUpdateKey, REPO };
