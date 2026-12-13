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
timing-safe, лимит попыток входа и числа писем, лимит размера JSON и WS-кадра, параметризованный SQL,
никаких путей из пользовательского ввода, проверка прав на каждый канал (DM видят только участники,
включая history, search, typing, signal, react), сервер не падает на мусорном вводе.
IP за туннелем: заголовок `CF-Connecting-IP`, доверять только если сокет с loopback.

### HTTP (CORS `*`, отвечать на OPTIONS)

- `GET /api/hello?nonce=<64 hex>` → `{app:"vibegram", version:1, sig: signChallenge(nonce)}` (без авторизации). Плохой nonce → 400.
- `POST /api/code` `{email, accessToken}` → `{ok}`: письмо с шестизначным кодом (10 минут, 5 попыток, не чаще раза в минуту).
- `POST /api/login` `{email, code, accessToken}` → `{token, user}`; если аккаунта нет — `{needName: true}`, и запрос
  повторяется с `username` (и необязательным `displayName`). Юзернейм меняется через `set_profile {username}`. Для аккаунта прошлой версии — с `oldUsername`, `oldPassword` (один раз привязывает почту).
  Почта видна только владельцу (`ready.me.email`). `/api/register` отвечает «обновите программу».
  - username: 3–24 символа `[a-zA-Zа-яА-ЯёЁ0-9_.-]`, уникален без учёта регистра (и для кириллицы); password: 6–128.
  - Ошибки: `{error: "текст по-русски"}` + 400/401/403/409/429. Неверный accessToken → 403.
  - Токен сессии хранится в БД (хешем) и переживает перезапуск.
- `POST /api/upload` — `Authorization: Bearer <token>`, тело = сырые байты, `X-File-Name: encodeURIComponent(name)`, `Content-Type` → `{file:{id,name,size,mime}}`. Максимум 50 МБ (→413). Потоково на диск.
- `GET /files/<id>` — id случайный (32 hex), без авторизации. Растровые картинки, audio, video — inline; всё остальное (в т.ч. svg, html) — `attachment`. `X-Content-Type-Options: nosniff`. Поддержать Range.

### WebSocket `/ws`

Первое сообщение `{t:"auth", token}` (иначе закрыть через 10 с). Ответ:

`{t:"ready", me: User, users: User[], channels: Channel[], voice: VoiceRoom[], media: 1, camera: 1}`

Плохой токен → `{t:"error", error, code:"auth"}` и закрытие с кодом 4001.

Запросы клиента несут `rid` (число). Ответ: `{t:"ok", rid, ...}` или `{t:"error", rid, error}`.

| Запрос | Ответ в `ok` | События |
|---|---|---|
| `history {channelId, before?, limit?}` (before = id сообщения, limit ≤100, по умолчанию 50) | `{messages: Message[] (по возрастанию id), hasMore}` | |
| `send {channelId, text, fileId?, replyTo?, nonce?}` (replyTo = id; text ≤4000; text или fileId обязателен; fileId только свой) | `{message}` | всем с доступом: `{t:"message", message, nonce?}` |
| `edit {messageId, text}` (только автор) | | `{t:"message_updated", message}` |
| `delete {messageId}` (автор, создатель группы/канала или владелец; в DM только автор) | | `{t:"message_deleted", channelId, messageId, last}` |
| `react {messageId, emoji}` (переключатель) | | `message_updated` |
| `typing {channelId}` | | остальным: `{t:"typing", channelId, userId}` |
| `read {channelId, messageId}` | | своим другим сессиям: `{t:"read", channelId, messageId}` |
| `create_chat {type:"group" или "channel", name}` (любой; не больше 20 своих, 500 всего) | `{channel}` | создателю `{t:"channel", channel}` |
| `find_chats {}` | `{chats:[{id,name,kind,ownerId,count,joined}]}` | |
| `join_chat {channelId}` | `{channel, voice}` | всем участникам `channel` |
| `leave_chat {channelId}` (создатель выйти не может) | | вышедшему `{t:"channel_deleted", channelId}`, остальным `channel` |
| `ban {userId, purge?}` (только владелец; закрывает соединения с кодом 4001, `purge` удаляет сообщения) | | `message_deleted`, `{t:"user", user}` |
| `unban {userId}` (только владелец) | | `{t:"user", user}` |
| `delete_channel {channelId}` (создатель или владелец; не DM) | | участникам `{t:"channel_deleted", channelId}` |
| `open_dm {userId}` (идемпотентно; можно с собой = «Избранное») | `{channel}` | обоим `{t:"channel", channel}` |
| `set_profile {displayName?, avatarFileId?, color?}` | `{user}` | `{t:"user", user}` |
| `search {query, channelId?}` (без учёта регистра и для кириллицы, ≤50, новые первыми) | `{messages}` | |
| `voice_join {channelId}` (группа или dm; выходит из прежней комнаты) | `{participants: Participant[]}` | всем с доступом: `{t:"voice_state", channelId, participants}` |
| `voice_leave {}` | | `voice_state` |
| `voice_update {muted?, deafened?, screen?}` | | `voice_state` |
| `signal {to: userId, data}` (только для версии 1.0: прямые соединения WebRTC) | | адресату: `{t:"signal", from: userId, data}` |
| `report {userId, messageId?, reason, comment?}` (reason: spam, insult, illegal, other; сообщение должно быть видно жалующемуся) | | команде `{t:"admin_changed"}` |
| `support_history {}` | `{messages: Support[]}` | |
| `support_send {text}` (≤2000) | `{message}` | автору и команде `{t:"support", message}`, команде `admin_changed` |
| `admin_overview {}` (команда) | `{stats, reports, tickets}` | |
| `admin_report {reportId, action}` (команда; dismiss, delete_message, ban) | | `message_deleted`, `user`, `admin_changed` |
| `admin_thread {userId}`, `admin_reply {userId, text}`, `admin_close {userId}` (команда) | переписка | `support`, `admin_changed` |
| `set_admin {userId, value}` (только владелец) | | `{t:"user", user}` |
| `forward {messageId, channelId, nonce?}` | `{message}` с `forwardedFrom` | `message` |
| `pin {channelId, messageId или null}` (создатель или владелец; в DM любой) | | участникам `channel` |
| `set_prefs {channelId, muted?, pinned?, folder?}` (личные настройки) | | своим сессиям `{t:"prefs", channelId, muted, pinned, folder}` |
| `ping {}` | `{}` | |
| `vote {messageId, option}` (переключатель) | | `message_updated` |
| `scheduled {channelId}`, `unschedule {id}` (только свои) | `{items:[{id,sendAt,text}]}` | |
| `chat_invite {channelId, reset?}` (администраторы чата) | `{code}` (16 hex) | |
| `join_invite {code}` | `{channel, voice}` | участникам `channel` |
| `set_private {channelId, value}` (создатель или владелец) | | участникам `channel` |
| `set_chat_admin {channelId, userId, value}` (создатель или владелец) | | участникам `channel` |

К `read` добавляется `{t:"peer_read", channelId, messageId}` остальным участникам. `Channel`: ещё `peerReadId, pinnedMessage, muted, pinned, folder, mentions`. `User`: ещё `status` (≤70, через `set_profile`) и `lastSeen`.

Команда сервера — владелец и администраторы (`User.isAdmin`). `ban`/`unban` доступны команде; администратора может
заблокировать только владелец. `Support {id, userId, staff, text, createdAt}` — кто именно из команды ответил, не сообщается.
Резервная копия (`server.backup(dir)`) запускается только из программы сервера, по сети её вызвать нельзя.
Админская программа (`{mode:"join", admin:true}`) — тот же клиент, открывающий панель; права проверяет сервер.

`send` принимает ещё `media` («voice» — аудиофайл до 15 минут, «circle» — видео до 60 с) и `duration`, `sticker`
(имя из набора клиента), `poll {question, options[2..10], multi?}`, `preview {url, title, description}` (url должен
быть в тексте), `ttl` (5, 60, 3600, 86400, 604800 секунд) и `sendAt` (тогда ответ `{scheduled}`, не больше 30
на человека). `create_chat` принимает `private`: такую группу не видно в `find_chats`, вход только по коду
`vg+<code>`. `Message`: ещё `media, duration, sticker, poll:{question,multi,options:[{text,userIds}]}, preview,
expiresAt`. `Channel`: ещё `private, admins`. Администраторы чата пишут в канале, удаляют и закрепляют сообщения,
приглашают по коду. Отложенные и исчезающие сообщения сервер обрабатывает раз в секунду.

Предпросмотр ссылки собирает программа отправителя (`src/main/preview.js`): только http(s) на стандартных портах
и только адреса из открытого интернета — домашняя сеть, этот ПК и VPN-диапазоны недоступны.

Дополнительные события: `{t:"presence", userId, online}`, `{t:"user", user}` (новый пользователь тоже).
Голосовое участие привязано к конкретному WS-соединению; обрыв = выход. Join того же пользователя
с другого соединения вытесняет старое (старому `{t:"voice_kicked"}`).

### Звук и экран (бинарные кадры WebSocket)

Клиент объявляет поддержку в `auth` (`media: 1, camera: 1`), сервер — в `ready` (так же).

```
клиент → сервер:  вид u8 | флаги u8 | номер u32 | время f64 | данные
сервер → клиент:  userId u32 | тот же кадр
```

Вид: 1 микрофон (Opus), 2 экран (VP8), 3 звук экрана (Opus), 4 камера (VP8;
только тем, кто объявил `camera`). Флаги: 1 — ключевой кадр, 2 — стерео,
4 — видео в полном диапазоне цвета, 8 — матрица BT.601 (иначе BT.709; сам VP8 этого не хранит). Числа big-endian.
Звук компьютера захватывается с `restrictOwnAudio`, чтобы голоса из Vibegram не возвращались собеседникам.
Сервер пересылает кадр только остальным участникам той же комнаты. Если получатель не успевает, кадры
выбрасываются (видео при очереди больше 1 МБ, звук — больше 2 МБ); после пропуска видео клиент ждёт ключевой кадр.
Участник без `media` помечен в `Participant` как `outdated: true`.

### Формы данных

```
User        {id, username, displayName, avatarFileId|null, color, online, isOwner, banned}
Channel     {id, name, kind:"group"|"channel"|"dm", members: number[], count: number, createdBy|null,
             lastMessageId|null, lastReadId|null, unread: number,
             last:{id,userId,text,fileName|null,createdAt}|null}
            Общих чатов нет: всё видят только участники. В "channel" пишет только createdBy, а members
            для подписчиков — лишь они сами (count — настоящее число).
Message     {id, channelId, userId, text, createdAt (ms), editedAt|null,
             file:{id,name,size,mime}|null, replyTo:{id,userId,text}|null,
             reactions:[{emoji, userIds:number[]}]}
Participant {userId, muted, deafened, screen, camera}
VoiceRoom   {channelId, participants: Participant[]}
```

id — целые числа (кроме id файла). Владелец (`isOwner`) — первый аккаунт, созданный с самого ПК сервера
(loopback без `CF-Connecting-IP` и `X-Forwarded-For`).
Новая база пуста. При обновлении со старых версий прежние общие чаты остаются в базе, но скрыты.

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
getAutostart()                // -> Promise<{available, enabled}>; setAutostart(enabled) -> то же
getUpdateVersion()            // -> Promise<string|null> скачанное обновление; installUpdate() перезапускает
onUpdateReady(cb)             // cb(version)
linkPreview(url)              // -> Promise<{url,title,description}|null>
watchKey(code|null)           // следить за клавишей (ptt.exe) -> Promise<boolean>; onKeyHeld(cb) // cb(зажата)
backup()                      // только сервер: выбрать папку и сделать копию
```

`HostStatus = {running, port, publicUrl|null, tunnel:"starting"|"online"|"error"|"off",
published: boolean, addresses: [{url, via}], message: string}`

`url` — базовый `http(s)://host[:port]` без завершающего `/`. WS: тот же хост, `ws(s)://…/ws`.
`accessToken` передаётся в code/login. Файлы: `url + "/files/" + id` (абсолютные URL не сохранять — адрес меняется).

## Почта (`src/main/mailer.js`)

Коды отправляет сервер через Gmail (`smtp.gmail.com:465`) паролем приложения. Настраивается в программе сервера
(«Почта для кодов»), хранится в `mail.json` в её папке данных, пароль зашифрован `safeStorage`. Мост:
`getMail()` → `{user, configured}`, `saveMail({user, pass})` — только у сервера. Без настроенной почты войти нельзя.

## Обновление и автозапуск (`src/main/updater.js`)

Только у установленного клиента (рядом с программой лежит `Uninstall Vibegram.exe`). Обновления берутся из релизов
GitHub (`electron-updater`): в релизе нужны `Vibegram-Setup.exe`, `Vibegram-Setup.exe.blockmap` и `latest.yml`,
тег `v<версия>`. Проверка при запуске и каждые 3 часа. Скрытая и незанятая программа (нет звонка, черновика,
неотправленного) ставит обновление сама и перезапускается скрытой, открытая показывает «Перезапустить», иначе
обновление встаёт при выходе. Автозапуск (`--hidden`, окно не показывается) включается при первом запуске.
Сервер владельца и переносные программы сами не обновляются.

## Интерфейс (поведение)

- Режим задан сборкой (`getMode()`), выбора нет: сразу вход/регистрация.
- Сессия (`mode`, invite, token) в `localStorage`. При запуске: host → `startHost()`, join → `resolveInvite(invite)`, затем WS auth.
- **Главное требование:** при обрыве WS клиент сам заново вызывает `resolveInvite` (адрес мог смениться) и переподключается с backoff (1–3 с), не теряя открытый канал и черновик; после переподключения догружает пропущенное. Обрыв голоса → автоматически снова войти в голосовую комнату.
- close 4001 / code "auth" → на экран входа.
- Хосту всегда доступна панель «Сервер»: статус туннеля и адреса.
- Макет как в Telegram: колонка папок («Все», «Личные», «Группы», «Каналы»), список чатов с поиском и кнопкой создания, переписка облачками, сведения справа по щелчку на шапке, меню по кнопке слева сверху. Демонстрация разворачивается на всё окно щелчком. Тёмная тема. Окно минимум 800×560.
- Голос и демонстрация экрана: WebCodecs, всё через сервер (прямых соединений между участниками нет). Мут, «оглушить», выход, индикатор говорящего, выбор экрана из `getScreenSources()`. Звонок в DM = `voice_join` на dm-канале, у собеседника баннер «Входящий звонок» с принять/отклонить. Если у участника старая версия — показать это.
- «Говорить по нажатию»: `build/ptt.exe` из `src/main/ptt.cs` (собирается `scripts/build.js` или `node scripts/ptt.js`
  компилятором из Windows), в сборке лежит в `resources/`. Без него клавиша действует только в окне Vibegram.
- Уведомления через `Notification`, когда окно не в фокусе.
- Весь пользовательский текст вставляется только через `textContent`/DOM API (никакого `innerHTML` с данными). CSP в `index.html`: `default-src 'self' file:; script-src 'self' file:; style-src 'self' file: 'unsafe-inline'; img-src 'self' file: data: blob: http: https:; media-src blob: data: http: https: mediastream:; connect-src http: https: ws: wss:`.
