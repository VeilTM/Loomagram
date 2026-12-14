# Сервер Vibegram на Ubuntu Desktop

Сервер работает на порту **47600** и принимает сообщения и звонки по WebSocket. Снаружи его открывает туннель Cloudflare, который вы настраиваете сами. Клиенты (Windows, Linux, Android) находят сервер по коду приглашения и берут его адрес из записи, которую сервер публикует сам, так что в клиентах ничего прописывать не нужно.

## 1. Установка

Скачайте `Vibegram-Server-x86_64.AppImage` из релиза [vibegram-server](https://github.com/VeilTM/vibegram-server/releases) (нужен вход в GitHub с доступом к репозиторию) и выполните:

```bash
sudo apt install -y libfuse2t64
chmod +x Vibegram-Server-x86_64.AppImage
```

## 2. Ключ сервера

Сервер хранит свой ключ в `~/.config/vibegram-server/host.json`. Если уже есть сервер на Windows, скопируйте его `host.json` с ПК на Ubuntu по защищённому каналу (не через чат и не в облако). Тогда код приглашения не изменится, и никому не придётся присылать новый.

Не давайте этот файл никому: в нём закрытый ключ сервера.

## 3. Туннель Cloudflare

В Zero Trust создайте туннель, установите его на Ubuntu командой из панели (`sudo cloudflared service install <токен>`), затем добавьте **Public Hostname**:

- Subdomain и домен: например `api` и `loomagram.site`;
- Service: `HTTP`;
- URL: `localhost:47600`.

Проверьте, что сервис запущен: `systemctl status cloudflared` должен показать `active (running)`.

## 4. Запуск сервера

Переменные задают постоянный адрес и отключают временный туннель `trycloudflare.com`:

```bash
VIBEGRAM_PUBLIC_URL=https://api.loomagram.site VIBEGRAM_TUNNEL=off ./Vibegram-Server-x86_64.AppImage
```

- `VIBEGRAM_PUBLIC_URL` — адрес без пути, только `https://`;
- `VIBEGRAM_TUNNEL=off` — не запускать свой туннель, потому что его уже ведёт cloudflared.

В окне сервера нажмите «Запустить сервер», затем настройте почту для кодов входа (меню → «Доступ к моему ПК» → «Почта»).

## 5. Проверка

```bash
curl -s "https://api.loomagram.site/api/hello?nonce=$(printf '%064d' 0)"
```

Ответ должен содержать `"app":"vibegram"` и подпись. Если вместо этого приходит ошибка Cloudflare, проверьте Public Hostname и `systemctl status cloudflared`.

## 6. Запуск после перезагрузки

Автозапуск из меню программы на сервере отключён, поэтому используйте пользовательский сервис systemd. Создайте файл `~/.config/systemd/user/vibegram-server.service`:

```ini
[Unit]
Description=Vibegram server
After=network-online.target

[Service]
Environment=VIBEGRAM_PUBLIC_URL=https://api.loomagram.site
Environment=VIBEGRAM_TUNNEL=off
ExecStart=/home/ИМЯ/Vibegram-Server-x86_64.AppImage --no-sandbox
Restart=on-failure

[Install]
WantedBy=default.target
```

Затем включите его и разрешите запуск без входа в систему:

```bash
systemctl --user daemon-reload
systemctl --user enable --now vibegram-server
sudo loginctl enable-linger "$USER"
```

Флаг `--no-sandbox` нужен на Ubuntu 24.04 и новее, где песочница Electron не работает без него. Окно сервера при этом всё равно открывается, если есть графический вход.

## Что проверить после запуска

- В окне сервера адрес «по своему адресу» указывает на `https://api.loomagram.site`.
- Клиент, которому дан код приглашения, подключается и показывает «по своему адресу».
- Звонки и сообщения работают через сервер; клиентам ничего отдельно настраивать не нужно.