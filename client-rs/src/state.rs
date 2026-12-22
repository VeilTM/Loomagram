//! Данные, которые показывает интерфейс: пользователи, чаты, сообщения. Всё в виде JSON сервера.
use serde_json::{json, Value};
use crate::rt::Instant;
use std::collections::HashMap;

pub fn int(v: &Value, key: &str) -> i64 {
    v.get(key).and_then(Value::as_i64).unwrap_or(0)
}
pub fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}
pub fn flag(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(false)
}

#[derive(Default)]
pub struct Data {
    pub me: Value,
    pub users: HashMap<i64, Value>,
    pub channels: Vec<Value>,
    pub messages: HashMap<i64, Vec<Value>>,
    pub more: HashMap<i64, bool>,
    pub typing: HashMap<(i64, i64), Instant>,
    pub voice: HashMap<i64, usize>,
    /// Кто сейчас в голосовых комнатах: канал -> участники как их присылает сервер.
    pub rooms: HashMap<i64, Vec<Value>>,
    pub blocked: Vec<i64>,
}

/// Новое сообщение от другого человека: для уведомления и счётчика.
pub struct Incoming {
    pub channel_id: i64,
    pub title: String,
    pub body: String,
    pub muted: bool,
}

impl Data {
    pub fn me_id(&self) -> i64 {
        int(&self.me, "id")
    }

    pub fn ready(&mut self, msg: &Value) {
        self.me = msg["me"].clone();
        self.users.clear();
        for user in msg["users"].as_array().into_iter().flatten() {
            self.users.insert(int(user, "id"), user.clone());
        }
        self.users.insert(self.me_id(), self.me.clone());
        self.channels = msg["channels"].as_array().cloned().unwrap_or_default();
        self.voice.clear();
        self.rooms.clear();
        for room in msg["voice"].as_array().into_iter().flatten() {
            self.set_room(int(room, "channelId"), room["participants"].clone());
        }
        self.blocked = msg["blocked"].as_array().map(|a| a.iter().filter_map(Value::as_i64).collect()).unwrap_or_default();
        self.messages.clear();
        self.more.clear();
        self.sort();
    }

    pub fn set_room(&mut self, channel: i64, participants: Value) {
        let list = participants.as_array().cloned().unwrap_or_default();
        self.voice.insert(channel, list.len());
        if list.is_empty() {
            self.rooms.remove(&channel);
        } else {
            self.rooms.insert(channel, list);
        }
    }

    pub fn channel(&self, id: i64) -> Option<&Value> {
        self.channels.iter().find(|c| int(c, "id") == id)
    }

    fn channel_mut(&mut self, id: i64) -> Option<&mut Value> {
        self.channels.iter_mut().find(|c| int(c, "id") == id)
    }

    pub fn user_name(&self, id: i64) -> String {
        match self.users.get(&id) {
            Some(u) if !text(u, "displayName").is_empty() => text(u, "displayName").to_string(),
            Some(u) => text(u, "username").to_string(),
            None => "Удалённый аккаунт".into(),
        }
    }

    /// Собеседник в личном чате (с собой это «Избранное»).
    pub fn peer(&self, channel: &Value) -> i64 {
        let me = self.me_id();
        channel["members"].as_array().and_then(|m| m.iter().filter_map(Value::as_i64).find(|id| *id != me)).unwrap_or(me)
    }

    pub fn title(&self, channel: &Value) -> String {
        if text(channel, "kind") == "dm" {
            let peer = self.peer(channel);
            if peer == self.me_id() { "Избранное".into() } else { self.user_name(peer) }
        } else if self.users.contains_key(&int(channel, "pageOf")) {
            self.user_name(int(channel, "pageOf")) // страница человека зовётся как он сам
        } else {
            text(channel, "name").to_string()
        }
    }

    pub fn is_online(&self, channel: &Value) -> bool {
        text(channel, "kind") == "dm" && self.users.get(&self.peer(channel)).map_or(false, |u| flag(u, "online"))
    }

    pub fn sort(&mut self) {
        self.channels.sort_by(|a, b| {
            let key = |c: &Value| (flag(c, "pinned"), c.pointer("/last/createdAt").and_then(Value::as_i64).unwrap_or(0), int(c, "id"));
            key(b).cmp(&key(a))
        });
    }

    pub fn upsert_channel(&mut self, channel: Value) {
        let id = int(&channel, "id");
        match self.channel_mut(id) {
            Some(old) => {
                // личные настройки и счётчик приходят отдельно, поэтому не затираем их, если их нет
                let mut merged = channel;
                for key in ["unread", "lastReadId", "muted", "pinned", "folder", "peerReadId"] {
                    if merged.get(key).is_none() {
                        merged[key] = old[key].clone();
                    }
                }
                *old = merged;
            }
            None => self.channels.push(channel),
        }
        self.sort();
    }

    pub fn add_message(&mut self, message: Value) {
        let channel_id = int(&message, "channelId");
        let Some(list) = self.messages.get_mut(&channel_id) else { return };
        let id = int(&message, "id");
        match list.iter().position(|m| int(m, "id") == id) {
            Some(i) => list[i] = message,
            None => {
                list.push(message);
                list.sort_by_key(|m| int(m, "id"));
            }
        }
    }

    /// Применяет событие сервера. -> новое сообщение от другого, если оно есть.
    pub fn push(&mut self, msg: &Value, selected: Option<i64>) -> Option<Incoming> {
        match text(msg, "t") {
            "message" => {
                let message = msg["message"].clone();
                let channel_id = int(&message, "channelId");
                let mine = int(&message, "userId") == self.me_id();
                self.add_message(message.clone());
                let title = self.channel(channel_id).map(|c| self.title(c)).unwrap_or_default();
                if let Some(channel) = self.channel_mut(channel_id) {
                    channel["last"] = json!({
                        "id": message["id"], "userId": message["userId"], "text": if message["sticker"].is_string() { json!("Стикер") } else { message["text"].clone() },
                        "fileName": message.pointer("/file/name"), "createdAt": message["createdAt"],
                    });
                    channel["lastMessageId"] = message["id"].clone();
                    if !mine && selected != Some(channel_id) {
                        channel["unread"] = json!(int(channel, "unread") + 1);
                    }
                }
                self.sort();
                if mine {
                    return None;
                }
                let muted = self.channel(channel_id).map_or(false, |c| flag(c, "muted"));
                let from = self.user_name(int(&message, "userId"));
                let body = match text(&message, "text") {
                    "" if message["sticker"].is_string() => "Стикер".into(),
                    "" => message.pointer("/file/name").and_then(Value::as_str).map(|n| format!("Файл: {n}")).unwrap_or_else(|| "Сообщение".into()),
                    t => t.chars().take(160).collect(),
                };
                let kind = self.channel(channel_id).map(|c| text(c, "kind").to_string()).unwrap_or_default();
                Some(Incoming { channel_id, title: if kind == "dm" { title } else { format!("{title}: {from}") }, body, muted })
            }
            "message_updated" => {
                self.add_message(msg["message"].clone());
                None
            }
            // ключи пришли позже списка: последние сообщения прочитаны заново
            "reopened" => {
                let id = msg.pointer("/channel/id").and_then(Value::as_i64).unwrap_or(0);
                if let Some(channel) = self.channel_mut(id) {
                    for key in ["last", "pinnedMessage"] {
                        let fresh = &msg["channel"][key];
                        if fresh.is_object() && channel[key]["id"] == fresh["id"] {
                            channel[key] = fresh.clone();
                        }
                    }
                }
                None
            }
            "comment" | "comment_deleted" => {
                let (channel, id) = msg.get("comment").map_or((int(msg, "channelId"), int(msg, "messageId")), |c| (int(c, "channelId"), int(c, "messageId")));
                if let (Some(post), Some(n)) = (self.messages.get_mut(&channel).and_then(|l| l.iter_mut().find(|m| int(m, "id") == id)), msg["count"].as_i64()) {
                    post["comments"] = json!(n);
                }
                None
            }
            "message_deleted" => {
                let (channel_id, id) = (int(msg, "channelId"), int(msg, "messageId"));
                if let Some(list) = self.messages.get_mut(&channel_id) {
                    list.retain(|m| int(m, "id") != id);
                }
                if let Some(channel) = self.channel_mut(channel_id) {
                    channel["last"] = msg.get("last").cloned().unwrap_or(Value::Null);
                }
                self.sort();
                None
            }
            "channel" => {
                self.upsert_channel(msg["channel"].clone());
                None
            }
            "channel_deleted" => {
                let id = int(msg, "channelId");
                self.channels.retain(|c| int(c, "id") != id);
                self.messages.remove(&id);
                None
            }
            "user" => {
                let user = msg["user"].clone();
                if int(&user, "id") == self.me_id() {
                    self.me = user.clone();
                }
                self.users.insert(int(&user, "id"), user);
                None
            }
            "presence" => {
                if let Some(user) = self.users.get_mut(&int(msg, "userId")) {
                    user["online"] = msg["online"].clone();
                }
                None
            }
            "typing" => {
                self.typing.insert((int(msg, "channelId"), int(msg, "userId")), Instant::now());
                None
            }
            "read" => {
                if let Some(channel) = self.channel_mut(int(msg, "channelId")) {
                    channel["lastReadId"] = msg["messageId"].clone();
                    channel["unread"] = json!(0);
                }
                None
            }
            "peer_read" => {
                if let Some(channel) = self.channel_mut(int(msg, "channelId")) {
                    channel["peerReadId"] = msg["messageId"].clone();
                }
                None
            }
            "prefs" => {
                if let Some(channel) = self.channel_mut(int(msg, "channelId")) {
                    for key in ["muted", "pinned", "folder"] {
                        channel[key] = msg[key].clone();
                    }
                }
                self.sort();
                None
            }
            "blocks" => {
                self.blocked = msg["users"].as_array().map(|a| a.iter().filter_map(Value::as_i64).collect()).unwrap_or_default();
                None
            }
            "voice_state" => {
                self.set_room(int(msg, "channelId"), msg["participants"].clone());
                None
            }
            _ => None,
        }
    }

    pub fn typing_in(&self, channel_id: i64) -> Vec<String> {
        self.typing
            .iter()
            .filter(|((c, u), at)| *c == channel_id && *u != self.me_id() && at.elapsed().as_secs() < 5)
            .map(|((_, u), _)| self.user_name(*u))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_is_titled_by_its_owner() {
        let mut d = Data::default();
        d.users.insert(3, json!({ "id": 3, "username": "liza", "displayName": "Лиза" }));
        let page = |owner: Value| json!({ "id": 9, "kind": "channel", "name": "старое имя", "pageOf": owner });
        assert_eq!(d.title(&page(json!(3))), "Лиза");
        assert_eq!(d.title(&page(json!(77))), "старое имя", "хозяина не знаем — берём имя сервера");
        assert_eq!(d.title(&page(Value::Null)), "старое имя");
    }

    #[test]
    fn list_is_reread_when_keys_arrive() {
        let mut d = Data { channels: vec![json!({ "id": 1, "kind": "dm", "last": { "id": 5, "text": "🔒", "enc": "x" } })], ..Data::default() };
        d.push(&json!({ "t": "reopened", "channel": { "id": 1, "last": { "id": 4, "text": "старое" } } }), None);
        assert_eq!(d.channels[0]["last"]["text"], "🔒", "за это время пришло новое сообщение");
        d.push(&json!({ "t": "reopened", "channel": { "id": 1, "last": { "id": 5, "text": "привет" } } }), None);
        assert_eq!(d.channels[0]["last"]["text"], "привет");
    }

    #[test]
    fn comment_count_reaches_the_open_chat() {
        let mut d = Data::default();
        d.messages.insert(9, vec![json!({ "id": 20, "channelId": 9, "comments": 0 })]);
        d.push(&json!({ "t": "comment", "comment": { "id": 1, "messageId": 20, "channelId": 9 }, "count": 1 }), None);
        assert_eq!(d.messages[&9][0]["comments"], 1);
        d.push(&json!({ "t": "comment_deleted", "id": 1, "messageId": 20, "channelId": 9, "count": 0 }), None);
        assert_eq!(d.messages[&9][0]["comments"], 0);
        d.push(&json!({ "t": "comment" }), None);
    }
}
