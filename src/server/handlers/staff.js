'use strict';

/* Команда сервера: жалобы, поддержка, администраторы. Команда — это владелец и назначенные им администраторы. */

const { check, isId, cleanText, RateLimiter } = require('../util');
const { HANDOFF } = require('../assistant');

const REASONS = new Set(['spam', 'insult', 'illegal', 'other']);
const ACTIONS = new Set(['dismiss', 'delete_message', 'ban']);
const MAX_SUPPORT = 2000;

function body(value, max, message) {
  check(typeof value === 'string' && value.length <= max * 2, message);
  const text = cleanText(value);
  check(text.length >= 1 && text.length <= max, message);
  return text;
}

function staffHandlers(ctx) {
  const { db, model, hub, toChannel, files } = ctx;
  const reportLimit = new RateLimiter(10, 60 * 60 * 1000);
  const supportLimit = new RateLimiter(20, 60 * 1000);

  const staffIds = () => db.all('SELECT id FROM users WHERE (is_owner = 1 OR is_admin = 1) AND banned = 0').map((r) => r.id);
  const toStaff = (payload, exceptUserId) => {
    for (const id of staffIds()) if (id !== exceptUserId) hub.sendUser(id, payload);
  };
  const changed = () => toStaff({ t: 'admin_changed' });

  function requireStaff(conn) {
    const user = model.userRow(conn.userId);
    check(model.isStaff(user), 'Это может только команда сервера', 403);
    return user;
  }

  function requireUser(userId) {
    const user = isId(userId) ? model.userRow(userId) : undefined;
    check(user, 'Пользователь не найден', 404);
    return user;
  }

  const publicReport = (r) => ({
    id: r.id, reporterId: r.reporter_id, targetId: r.target_id, messageId: r.message_id,
    text: r.text, fileName: r.file_name, reason: r.reason, comment: r.comment,
    status: r.status, action: r.action, resolvedBy: r.resolved_by, createdAt: r.created_at, note: r.note, category: r.category,
  });

  // staff: ответ команды. Кто именно из команды ответил, человеку не сообщаем.
  const publicSupport = (r) => ({
    id: r.id, userId: r.user_id, staff: r.from_id !== r.user_id, text: r.text, createdAt: r.created_at,
  });

  function saveSupport(userId, fromId, text) {
    const { lastInsertRowid } = db.run('INSERT INTO support_messages (user_id, from_id, text, created_at) VALUES (?, ?, ?, ?)',
      userId, fromId, text, Date.now());
    db.run(`INSERT INTO support_tickets (user_id, status) VALUES (?, 'open')
            ON CONFLICT (user_id) DO UPDATE SET status = 'open'`, userId);
    const message = publicSupport(db.get('SELECT * FROM support_messages WHERE id = ?', Number(lastInsertRowid)));
    hub.sendUser(userId, { t: 'support', message });
    toStaff({ t: 'support', message }, userId);
    changed();
    return { message };
  }

  const thread = (userId) =>
    db.all('SELECT * FROM (SELECT * FROM support_messages WHERE user_id = ? ORDER BY id DESC LIMIT 200) ORDER BY id', userId)
      .map(publicSupport);

  const count = (sql) => db.get(sql).n;

  // note — объяснение нейронки; у решений, принятых человеком, его нет.
  function resolveReport(staff, report, action, note = '') {
    // у жалобы с категорией (проверка сообщений) бан вечный, а само сообщение удаляется
    const forever = action === 'ban' && Boolean(report.category);
    if (action === 'ban') ctx.ban(staff, requireUser(report.target_id), false, forever);
    if (action === 'delete_message' || forever) {
      const message = report.message_id ? model.messageRow(report.message_id) : undefined;
      if (message) {
        db.run('DELETE FROM messages WHERE id = ?', message.id);
        files.removeUnused([message.file_id]);
        toChannel(model.channelRow(message.channel_id), {
          t: 'message_deleted', channelId: message.channel_id, messageId: message.id,
          last: model.lastMessage(message.channel_id),
        });
      }
    }
    db.run(`UPDATE reports SET status = 'closed', action = ?, resolved_by = ?, note = ? WHERE id = ?`, action, staff.id, note, report.id);
    changed();
  }

  // тем же пользуется нейронка
  Object.assign(ctx, { resolveReport, saveSupport, adminChanged: changed });

  return {
    report(conn, { userId, messageId, reason, comment, quote }) {
      const target = requireUser(userId);
      check(target.id !== conn.userId, 'На себя пожаловаться нельзя');
      check(REASONS.has(reason), 'Выберите причину');
      const note = comment === undefined || comment === '' ? '' : body(comment, 500, 'Комментарий: до 500 символов');
      let message = null;
      let fileName = null;
      let sealedText = null;
      if (messageId !== undefined && messageId !== null) {
        // Жаловаться можно только на то, что человек видит сам: копия уйдёт команде.
        ({ message } = model.requireMessage(conn.userId, messageId));
        check(message.user_id === target.id, 'Это сообщение другого человека');
        // Зашифрованное сервер прочитать не может: текст присылает тот, кто жалуется, и проверить его нечем.
        if (message.extra && JSON.parse(message.extra).e2e) {
          sealedText = `[зашифровано, со слов жалобщика] ${body(quote, 4000, 'Обновите Loomagram, чтобы пожаловаться на это сообщение')}`;
        }
        if (message.file_id && !sealedText) fileName = db.get('SELECT name FROM files WHERE id = ?', message.file_id)?.name ?? null;
      }
      const same = db.get(
        `SELECT 1 AS x FROM reports WHERE status = 'open' AND reporter_id = ? AND target_id = ? AND message_id IS ?`,
        conn.userId, target.id, message ? message.id : null,
      );
      check(!same, 'Такая жалоба уже отправлена');
      check(reportLimit.hit(conn.userId), 'Слишком много жалоб. Попробуйте позже', 429);
      db.run(
        `INSERT INTO reports (reporter_id, target_id, message_id, text, file_name, reason, comment, created_at, unverified)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`,
        conn.userId, target.id, message ? message.id : null, sealedText ?? message?.text ?? '', fileName, reason, note, Date.now(),
        sealedText ? 1 : 0,
      );
      changed();
      ctx.assistant?.kick();
    },

    support_history(conn) {
      return { messages: thread(conn.userId) };
    },

    support_send(conn, { text }) {
      const message = body(text, MAX_SUPPORT, 'Напишите от 1 до 2000 символов');
      check(supportLimit.hit(conn.userId), 'Слишком часто. Подождите минуту', 429);
      const saved = saveSupport(conn.userId, conn.userId, message);
      ctx.assistant?.kick();
      return saved;
    },

    admin_overview(conn) {
      requireStaff(conn);
      return {
        assistant: ctx.assistant?.status() ?? null,
        stats: {
          users: count('SELECT COUNT(*) AS n FROM users'),
          online: hub.users.size,
          banned: count('SELECT COUNT(*) AS n FROM users WHERE banned = 1'),
          chats: count('SELECT COUNT(*) AS n FROM channels WHERE type IS NOT NULL'),
          messages: count('SELECT COUNT(*) AS n FROM messages'),
          storage: count('SELECT COALESCE(SUM(size), 0) AS n FROM files'),
        },
        reports: db.all(`SELECT * FROM reports ORDER BY status = 'open' DESC, id DESC LIMIT 200`).map(publicReport),
        tickets: db.all(
          `SELECT t.user_id, t.status, m.text, m.from_id, m.created_at FROM support_tickets t
           JOIN support_messages m ON m.id = (SELECT MAX(id) FROM support_messages WHERE user_id = t.user_id)
           ORDER BY t.status = 'open' DESC, m.id DESC LIMIT 200`,
        ).map((r) => ({
          userId: r.user_id,
          status: r.status,
          text: r.text.slice(0, 200),
          createdAt: r.created_at,
          waiting: r.status === 'open' && (r.from_id === r.user_id || r.text === HANDOFF),
        })),
      };
    },

    admin_report(conn, { reportId, action }) {
      const staff = requireStaff(conn);
      check(ACTIONS.has(action), 'Неизвестное действие');
      const report = isId(reportId) ? db.get('SELECT * FROM reports WHERE id = ?', reportId) : undefined;
      check(report && report.status === 'open', 'Жалоба уже закрыта или не найдена', 404);
      resolveReport(staff, report, action);
    },

    admin_thread(conn, { userId }) {
      requireStaff(conn);
      return { messages: thread(requireUser(userId).id) };
    },

    admin_reply(conn, { userId, text }) {
      requireStaff(conn);
      const user = requireUser(userId);
      check(user.id !== conn.userId, 'Себе отвечать незачем');
      return saveSupport(user.id, conn.userId, body(text, MAX_SUPPORT, 'Напишите от 1 до 2000 символов'));
    },

    admin_close(conn, { userId }) {
      requireStaff(conn);
      const { id } = requireUser(userId);
      db.run("UPDATE support_tickets SET status = 'closed' WHERE user_id = ?", id);
      db.run('DELETE FROM settings WHERE name = ?', `operator:${id}`); // снова отвечает нейронка
      changed();
    },

    set_assistant(conn, { value }) {
      check(model.userRow(conn.userId).is_owner === 1, 'Это может только владелец сервера', 403);
      check(ctx.assistant, 'На этом сервере нейронка не подключена');
      ctx.assistant.setEnabled(value === true);
      changed();
    },

    set_admin(conn, { userId, value }) {
      check(model.userRow(conn.userId).is_owner === 1, 'Это может только владелец сервера', 403);
      const user = requireUser(userId);
      check(user.is_owner !== 1, 'Владелец и так главный');
      check(user.bot_owner === null, 'Бота нельзя сделать администратором');
      db.run('UPDATE users SET is_admin = ? WHERE id = ?', value === true ? 1 : 0, user.id);
      hub.broadcast({ t: 'user', user: model.publicUser(model.userRow(user.id)) });
      changed();
    },
  };
}

module.exports = { staffHandlers };
