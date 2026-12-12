# Vibegram: протокол и устройство

Мессенджер на Electron. Из одного кода собираются две программы: сервер владельца и клиент для всех,
в который вшито приглашение на этот сервер (`resources/vibegram.json` = `{mode, invite}`).
Интерфейс на русском языке.

## Раскладка

- `src/server/` — HTTP + WebSocket сервер (CommonJS, Node 22+, `ws`, `node:sqlite`; без нативных модулей и без Electron).
- `src/renderer/` — интерфейс: `index.html`, CSS, обычные `<script>` (НЕ ES-модули, грузится по `file://`), без сборки и без внешних CDN.
- `src/main/` — Electron main + preload, туннель, поиск адреса.
- `test/` — тесты на `node --test`.

## Сервер

`src/server/index.js` экспортирует:

```js
async function startServer({ dataDir, port = 0, host = '0.0.0.0', accessToken, signChallenge })
// accessToken: string; signChallenge: (nonceHex: string) => string
// -> { port: number, close(): Promise<void> }
module.exports = { startServer }
```

`port` занят → ошибка наружу (выбор другого порта делает вызывающий).

Сервер доступен из интернета через туннель, поэтому: пароли через scrypt, сравнения секретов
timing-safe, лимит попыток login/register, лимит размера JSON и WS-кадра, параметризованный SQL,
никаких путей из пользовательского ввода, проверка прав на каждый канал (DM видят только участники,
включая history, search, typing, signal, react), сервер не падает на мусорном вводе.
IP за туннелем: заголовок `CF-Connecting-IP`, доверять только если сокет с loopback.

### HTTP (CORS `*`, отвечать на OPTIONS)

- `GET /api/hello?nonce=<64 hex>` → `{app:"vibegram", version:1, sig: signChallenge(nonce)}` (без авторизации). Плохой nonce → 400.
- `POST /api/register` `{username, password, accessToken}` → `{token, user}`
- `POST /api/login` `{username, password, accessToken}` → `{token, user}`
  - username: 3–24 символа `[a-zA-Zа-яА-ЯёЁ0-9_.-]`, уникален без учёта регистра (и для кириллицы); password: 6–128.
  - Ошибки: `{error: "текст по-русски"}` + 400/401/403/409/429. Неверный accessToken → 403.
  - Токен сессии хранится в БД (хешем) и переживает перезапуск.
- `POST /api/upload` — `Authorization: Bearer <token>`, тело = сырые байты, `X-File-Name: encodeURIComponent(name)`, `Content-Type` → `{file:{id,name,size,mime}}`. Максимум 50 МБ (→413). Потоково на диск.
- `GET /files/<id>` — id случайный (32 hex), без авторизации. Растровые картинки, audio, video — inline; всё остальное (в т.ч. svg, html) — `attachment`. `X-Content-Type-Options: nosniff`. Поддержать Range.

### WebSocket `/ws`

Первое сообщение `{t:"auth", token}` (иначе закрыть через 10 с). Ответ:

`{t:"ready", me: User, users: User[], channels: Channel[], voice: VoiceRoom[]}`

Плохой токен → `{t:"error", error, code:"auth"}` и закрытие с кодом 4001.

Запросы клиента несут `rid` (число). Ответ: `{t:"ok", rid, ...}` или `{t:"error", rid, error}`.

| Запрос | Ответ в `ok` | События |
|---|---|---|
| `history {channelId, before?, limit?}` (before = id сообщения, limit ≤100, по умолчанию 50) | `{messages: Message[] (по возрастанию id), hasMore}` | |
| `send {channelId, text, fileId?, replyTo?, nonce?}` (replyTo = id; text ≤4000; text или fileId обязателен; fileId только свой) | `{message}` | всем с доступом: `{t:"message", message, nonce?}` |
| `edit {messageId, text}` (только автор) | | `{t:"message_updated", message}` |
| `delete {messageId}` (автор или владелец; в DM только автор) | | `{t:"message_deleted", channelId, messageId}` |
| `react {messageId, emoji}` (переключатель) | | `message_updated` |
| `typing {channelId}` | | остальным: `{t:"typing", channelId, userId}` |
| `read {channelId, messageId}` | | своим другим сессиям: `{t:"read", channelId, messageId}` |
| `create_channel {name, kind:"text" или "voice"}` (только владелец) | `{channel}` | `{t:"channel", channel}` |
| `ban {userId, purge?}` (только владелец; закрывает соединения с кодом 4001, `purge` удаляет сообщения) | | `message_deleted`, `{t:"user", user}` |
| `unban {userId}` (только владелец) | | `{t:"user", user}` |
| `delete_channel {channelId}` (создатель или владелец; не DM) | | `{t:"channel_deleted", channelId}` |
| `open_dm {userId}` (идемпотентно; можно с собой = «Избранное») | `{channel}` | обоим `{t:"channel", channel}` |
| `set_profile {displayName?, avatarFileId?, color?}` | `{user}` | `{t:"user", user}` |
| `search {query, channelId?}` (без учёта регистра и для кириллицы, ≤50, новые первыми) | `{messages}` | |
| `voice_join {channelId}` (voice или dm; выходит из прежней комнаты) | `{participants: Participant[]}` | всем с доступом: `{t:"voice_state", channelId, participants}` |
| `voice_leave {}` | | `voice_state` |
| `voice_update {muted?, deafened?, screen?}` | | `voice_state` |
| `signal {to: userId, data}` (только для версии 1.0: прямые соединения WebRTC) | | адресату: `{t:"signal", from: userId, data}` |
| `ping {}` | `{}` | |

Дополнительные события: `{t:"presence", userId, online}`, `{t:"user", user}` (новый пользователь тоже).
Голосовое участие привязано к конкретному WS-соединению; обрыв = выход. Join того же пользователя
с другого соединения вытесняет старое (старому `{t:"voice_kicked"}`).

### Звук и экран (бинарные кадры WebSocket)

Клиент объявляет поддержку в `auth` (`media: 1`), сервер — в `ready` (`media: 1`).

```
клиент → сервер:  вид u8 | флаги u8 | номер u32 | время f64 | данные
сервер → клиент:  userId u32 | тот же кадр
```

Вид: 1 микрофон (Opus), 2 экран (VP8), 3 звук экрана (Opus). Флаги: 1 — ключевой кадр, 2 — стерео. Числа big-endian.
Сервер пересылает кадр только остальным участникам той же комнаты. Если получатель не успевает, кадры
выбрасываются (видео при очереди больше 1 МБ, звук — больше 2 МБ); после пропуска видео клиент ждёт ключевой кадр.
Участник без `media` помечен в `Participant` как `outdated: true`.

### Формы данных

```
User        {id, username, displayName, avatarFileId|null, color, online, isOwner, banned}
Channel     {id, name, kind:"text"|"voice"|"dm", members: number[] (только dm), createdBy|null,
             lastMessageId|null, lastReadId|null, unread: number}
Message     {id, channelId, userId, text, createdAt (ms), editedAt|null,
             file:{id,name,size,mime}|null, replyTo:{id,userId,text}|null,
             reactions:[{emoji, userIds:number[]}]}
Participant {userId, muted, deafened, screen}
VoiceRoom   {channelId, participants: Participant[]}
```

id — целые числа (кроме id файла). Владелец (`isOwner`) — первый аккаунт, созданный с самого ПК сервера
(loopback без `CF-Connecting-IP` и `X-Forwarded-For`).
При создании БД: текстовый канал «общий» и голосовой «Голосовая».

Лимиты для всех, кроме владельца: 3 новых аккаунта с адреса в сутки, 10 сообщений за 10 с,
500 МБ загрузок в сутки, 5 ГБ файлов на сервер.

## Мост preload → renderer: `window.vibegram`

```js
getMode()        // -> Promise<{mode: "host"|"join", invite|null}> — из сборки
quit()           // -> Promise<void>
showWindow()     // -> Promise<void> (достать окно из трея)
startHost()      // -> Promise<{invite, url, accessToken, status: HostStatus}>  (идемпотентно)
stopHost()       // -> Promise<void>
onHostStatus(cb) // cb(status: HostStatus)
getHostStatus()  // -> Promise<HostStatus>
resolveInvite(invite) // -> Promise<{url, accessToken, via: "lan"|"tailscale"|"internet"|"custom"}>; reject(Error с русским текстом)
copyText(text)   // -> Promise<void>
getScreenSources()            // -> Promise<[{id, name, thumbnail (dataURL)}]>
selectScreenSource(id, audio) // -> Promise<void>; после этого вызвать navigator.mediaDevices.getDisplayMedia({video:true, audio})
setBadge(count)               // число непрочитанных (мигание/счётчик в трее)
```

`HostStatus = {running, port, publicUrl|null, tunnel:"starting"|"online"|"error"|"off",
published: boolean, addresses: [{url, via}], message: string}`

`url` — базовый `http(s)://host[:port]` без завершающего `/`. WS: тот же хост, `ws(s)://…/ws`.
`accessToken` передаётся в register/login. Файлы: `url + "/files/" + id` (абсолютные URL не сохранять — адрес меняется).

## Интерфейс (поведение)

- Режим задан сборкой (`getMode()`), выбора нет: сразу вход/регистрация.
- Сессия (`mode`, invite, token) в `localStorage`. При запуске: host → `startHost()`, join → `resolveInvite(invite)`, затем WS auth.
- **Главное требование:** при обрыве WS клиент сам заново вызывает `resolveInvite` (адрес мог смениться) и переподключается с backoff (1–3 с), не теряя открытый канал и черновик; после переподключения догружает пропущенное. Обрыв голоса → автоматически снова войти в голосовую комнату.
- close 4001 / code "auth" → на экран входа.
- Хосту всегда доступна панель «Сервер»: статус туннеля и адреса.
- Макет: слева список (текстовые каналы, голосовые с участниками, личные чаты с аватарками и бейджами непрочитанного), по центру чат (лента, даты, ответы, реакции, файлы, превью картинок, drag&drop и вставка из буфера), справа участники (сворачивается). Тёмная тема. Окно минимум 800×560.
- Голос и демонстрация экрана: WebCodecs, всё через сервер (прямых соединений между участниками нет). Мут, «оглушить», выход, индикатор говорящего, выбор экрана из `getScreenSources()`. Звонок в DM = `voice_join` на dm-канале, у собеседника баннер «Входящий звонок» с принять/отклонить. Если у участника старая версия — показать это.
- Уведомления через `Notification`, когда окно не в фокусе.
- Весь пользовательский текст вставляется только через `textContent`/DOM API (никакого `innerHTML` с данными). CSP в `index.html`: `default-src 'self' file:; script-src 'self' file:; style-src 'self' file: 'unsafe-inline'; img-src 'self' file: data: blob: http: https:; media-src blob: data: http: https: mediastream:; connect-src http: https: ws: wss:`.
