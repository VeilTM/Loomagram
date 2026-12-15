# Боты Loomagram

Бот — это ваша программа, которая отвечает в чатах. Она может работать на любом компьютере с интернетом:
адрес сервера находит сама.

## 1. Создайте бота

В Loomagram: меню → **«Мои боты»** → имя и юзернейм (должен заканчиваться на `bot`) → **«Создать бота»**.
Скопируйте ключ: он показывается один раз. Никому его не присылайте и не выкладывайте в интернет.

## 2. Подготовьте компьютер

Нужны [Node.js](https://nodejs.org) 22 или новее и Git.

```powershell
git clone https://github.com/VeilTM/Loomagram.git
cd Loomagram
npm install --omit=dev
```

## 3. Напишите бота

Сохраните в файл `bot/my-bot.js`:

```js
const { createBot } = require('./vibegram-bot');

const bot = createBot(process.env.VIBEGRAM_BOT);

bot.command('start', (message) => message.reply('Привет! Напиши /roll'));
bot.command('roll', (message) => message.reply(`Выпало ${1 + Math.floor(Math.random() * 6)}`));
bot.on('message', (message) => message.reply(`Вы написали: ${message.text}`));

bot.start().then(() => console.log(`Бот @${bot.me.username} работает`));
```

## 4. Запустите

```powershell
$env:VIBEGRAM_BOT = 'вставьте ключ'
node bot/my-bot.js
```

Напишите боту в личку или добавьте в группу: «⋮» вверху чата → **«Добавить бота»**.

## Что есть в библиотеке

| Что | Зачем |
|---|---|
| `bot.command('имя', fn)` | ответ на `/имя`; слова после команды — в `message.args` |
| `bot.on('message', fn)` | все остальные сообщения |
| `message.reply(текст)` | ответить на это сообщение |
| `bot.send(channelId, текст)` | написать в чат, где бот уже есть |
| `bot.stop()` | отключиться |

`message`: `id`, `channelId`, `userId`, `text`, `args`.

Бот не может писать первым в личку, создавать чаты и жаловаться. Сообщения ботов проверяются так же, как сообщения людей.
