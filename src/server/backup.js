'use strict';

/* Резервная копия: <папка>/vibegram-backup/<дата>/vibegram.db и общая для всех копий папка files.
   Загруженные файлы не меняются, поэтому копируются только новые. */

const fs = require('node:fs');
const path = require('node:path');

const KEEP = 7;

async function backup({ db, dataDir }, target) {
  const root = path.join(path.resolve(target), 'vibegram-backup');
  const filesDir = path.join(root, 'files');
  const stamp = new Date().toISOString().replace(/[:.]/g, '-');
  const dir = path.join(root, stamp);
  await fs.promises.mkdir(dir, { recursive: true });
  await fs.promises.mkdir(filesDir, { recursive: true });

  db.run('VACUUM INTO ?', path.join(dir, 'vibegram.db'));

  const ids = db.all('SELECT id FROM files').map((row) => row.id);
  const have = new Set(await fs.promises.readdir(filesDir));
  for (const id of ids) {
    if (have.has(id)) continue;
    await fs.promises.copyFile(path.join(dataDir, 'files', id), path.join(filesDir, id))
      .catch((error) => { if (error.code !== 'ENOENT') throw error; });
  }

  // Старые копии базы убираем; files не трогаем: на них могут ссылаться оставшиеся копии.
  const copies = (await fs.promises.readdir(root)).filter((name) => /^\d{4}-\d\d-\d\dT/.test(name)).sort();
  for (const name of copies.slice(0, -KEEP)) await fs.promises.rm(path.join(root, name), { recursive: true, force: true });
  return { dir, files: ids.length };
}

module.exports = { backup };
