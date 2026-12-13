'use strict';

/* Заголовок и описание страницы по ссылке из сообщения. Ходит только в открытый интернет:
   ссылку мог подсунуть собеседник, и она не должна доставать до роутера или программ на этом ПК. */

const dns = require('node:dns');
const http = require('node:http');
const https = require('node:https');
const net = require('node:net');

const LIMIT = 256 * 1024;
const TIMEOUT = 4000;

// Два списка: общий сверял бы IPv4 и с правилом ::/8, где лежат адреса вида ::ffff:a.b.c.d.
const blocked = new net.BlockList();
const blocked6 = new net.BlockList();
for (const [address, prefix] of [
  ['0.0.0.0', 8], ['10.0.0.0', 8], ['100.64.0.0', 10], ['127.0.0.0', 8], ['169.254.0.0', 16],
  ['172.16.0.0', 12], ['192.0.0.0', 24], ['192.168.0.0', 16], ['198.18.0.0', 15], ['224.0.0.0', 3],
  // Radmin VPN раздаёт друзьям адреса 26.x.x.x
  ['26.0.0.0', 8],
]) blocked.addSubnet(address, prefix, 'ipv4');
for (const [address, prefix] of [['::', 8], ['64:ff9b::', 96], ['fc00::', 7], ['fe80::', 10], ['ff00::', 8], ['2002::', 16]]) {
  blocked6.addSubnet(address, prefix, 'ipv6');
}

const isPublic = (address) => {
  const family = net.isIP(address);
  if (family === 4) return !blocked.check(address, 'ipv4');
  return family === 6 && !blocked6.check(address, 'ipv6');
};

// Проверяется именно тот адрес, к которому пойдёт соединение: подмена DNS между проверкой и запросом не поможет.
function guardedLookup(hostname, options, callback) {
  dns.lookup(hostname, { ...options, all: true }, (error, addresses) => {
    if (error) return callback(error);
    if (!addresses.length || !addresses.every((a) => isPublic(a.address))) return callback(new Error('адрес не из интернета'));
    return options.all ? callback(null, addresses) : callback(null, addresses[0].address, addresses[0].family);
  });
}

function parse(url) {
  let parsed;
  try {
    parsed = new URL(url);
  } catch {
    return null;
  }
  if (!['http:', 'https:'].includes(parsed.protocol) || parsed.port || parsed.username || parsed.password) return null;
  const host = parsed.hostname.replace(/^\[|\]$/g, '');
  if (net.isIP(host) && !isPublic(host)) return null;
  return parsed;
}

function download(url, deadline, redirects) {
  return new Promise((resolve) => {
    const parsed = parse(url);
    if (!parsed || redirects > 3) return resolve(null);
    const request = (parsed.protocol === 'https:' ? https : http).get(parsed, {
      lookup: guardedLookup,
      signal: AbortSignal.timeout(Math.max(1, deadline - Date.now())),
      headers: { 'User-Agent': 'Vibegram-preview', Accept: 'text/html', 'Accept-Encoding': 'identity' },
    }, (response) => {
      const { statusCode, headers } = response;
      if (statusCode >= 300 && statusCode < 400 && headers.location) {
        response.destroy();
        let next;
        try {
          next = new URL(headers.location, parsed).href;
        } catch {
          return resolve(null);
        }
        return resolve(download(next, deadline, redirects + 1));
      }
      if (statusCode !== 200 || !/^text\/html\b/i.test(headers['content-type'] || '')) {
        response.destroy();
        return resolve(null);
      }
      const chunks = [];
      let size = 0;
      const finish = () => resolve(decode(Buffer.concat(chunks), headers['content-type']));
      response.on('data', (chunk) => {
        chunks.push(chunk);
        size += chunk.length;
        if (size >= LIMIT) {
          finish();
          response.destroy();
        }
      });
      response.on('end', finish);
      response.on('error', () => resolve(null));
    });
    request.on('error', () => resolve(null));
  });
}

function decode(buffer, contentType) {
  const declared = /charset=["']?([\w-]+)/i.exec(contentType || '')?.[1]
    ?? /<meta[^>]+charset=["']?([\w-]+)/i.exec(buffer.toString('latin1', 0, 4096))?.[1];
  try {
    return new TextDecoder(declared || 'utf-8').decode(buffer);
  } catch {
    return buffer.toString('utf8');
  }
}

const ENTITIES = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", nbsp: ' ', mdash: '—', ndash: '–', laquo: '«', raquo: '»' };
const unescape = (text) => text.replace(/&(#x?[0-9a-f]+|\w+);/gi, (whole, code) => {
  if (code[0] !== '#') return ENTITIES[code.toLowerCase()] ?? whole;
  const point = code[1] === 'x' || code[1] === 'X' ? parseInt(code.slice(2), 16) : Number(code.slice(1));
  return point > 0 && point <= 0x10ffff ? String.fromCodePoint(point) : whole;
}).replace(/\s+/g, ' ').trim();

function extract(html) {
  const meta = {};
  for (const [tag] of html.matchAll(/<meta\b[^>]{0,1000}>/gi)) {
    const attrs = {};
    for (const [, name, a, b] of tag.matchAll(/([\w:-]+)\s*=\s*(?:"([^"]*)"|'([^']*)')/g)) attrs[name.toLowerCase()] = a ?? b;
    const key = (attrs.property || attrs.name || '').toLowerCase();
    if (key && attrs.content !== undefined) meta[key] ??= attrs.content;
  }
  const title = unescape(meta['og:title'] || /<title[^>]*>([^<]{0,500})<\/title>/i.exec(html)?.[1] || '');
  const description = unescape(meta['og:description'] || meta.description || '');
  return title ? { title: title.slice(0, 140), description: description.slice(0, 240) } : null;
}

/** -> {url, title, description} или null. */
async function fetchPreview(url) {
  if (typeof url !== 'string' || url.length > 500) return null;
  const html = await download(url, Date.now() + TIMEOUT, 0);
  const card = html && extract(html);
  return card ? { url, ...card } : null;
}

module.exports = { fetchPreview, extract, isPublic, parse, guardedLookup };
