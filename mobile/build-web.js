'use strict';
// Собирает веб-часть Android: интерфейс программы + мост и телефонная раскладка из mobile/web.
// Приглашение берётся из build/client.json (его готовит `npm run build`).
const fs = require('node:fs');
const path = require('node:path');

const root = path.join(__dirname, '..');
const www = process.argv[2] || path.join(__dirname, 'www');

fs.mkdirSync(www, { recursive: true });
fs.cpSync(path.join(root, 'src', 'renderer'), www, { recursive: true });
fs.cpSync(path.join(__dirname, 'web'), path.join(www, 'phone'), { recursive: true });
// телефонная раскладка общая с веб-версией
for (const name of ['phone.css', 'phone.js']) fs.copyFileSync(path.join(root, 'src', 'web', name), path.join(www, 'phone', name));
fs.copyFileSync(path.join(root, 'node_modules', 'nostr-tools', 'lib', 'nostr.bundle.js'), path.join(www, 'phone', 'nostr.js'));
const config = JSON.parse(fs.readFileSync(path.join(root, 'build', 'client.json'), 'utf8'));
// тот же адрес, что и в программах для компьютера: клиент подключается напрямую
const serverUrl = process.env.VIBEGRAM_SERVER_URL || 'https://loomagram.site';
fs.writeFileSync(path.join(www, 'vibegram.json'), JSON.stringify({ mode: 'join', invite: config.invite, url: serverUrl }));

const file = path.join(www, 'index.html');
let html = fs.readFileSync(file, 'utf8');
function replace(from, to) {
  if (!html.includes(from)) throw new Error(`index.html: нет «${from}»`);
  html = html.replace(from, to);
}
replace('initial-scale=1"', 'initial-scale=1, maximum-scale=1, viewport-fit=cover"');
replace('<link rel="stylesheet" href="css/motion.css">',
  '<link rel="stylesheet" href="css/motion.css">\n  <link rel="stylesheet" href="phone/phone.css">');
replace('<script src="js/util.js"></script>',
  '<script src="phone/nostr.js"></script>\n  <script src="phone/resolve.js"></script>\n  <script src="phone/bridge.js"></script>\n  <script src="js/util.js"></script>');
replace('<script src="js/app.js"></script>', '<script src="js/app.js"></script>\n  <script src="phone/phone.js"></script>');
fs.writeFileSync(file, html);
console.log(`веб-часть готова: ${www}`);
