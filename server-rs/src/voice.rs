//! Голосовые комнаты (только в памяти). Участие привязано к соединению,
//! человек одновременно находится не больше чем в одной комнате.
use crate::app::{Ctx, Participant};
use crate::hub::Conn;
use crate::p;
use crate::util::*;
use serde_json::{json, Value};
use std::sync::Arc;

const HEADER: usize = 14;
const SCREEN: u8 = 2;
const CAMERA: u8 = 4;
const MAX_VIDEO_BACKLOG: usize = 1024 * 1024;
const MAX_AUDIO_BACKLOG: usize = 2 * 1024 * 1024;

impl Ctx {
    fn participants(&self, channel_id: i64) -> Vec<Value> {
        let rooms = self.rooms.lock().unwrap();
        let mut list: Vec<(&i64, &Participant)> = rooms.get(&channel_id).map(|r| r.iter().collect()).unwrap_or_default();
        list.sort_by_key(|(id, _)| **id);
        list.into_iter()
            .map(|(user_id, p)| {
                let mut v = json!({
                    "userId": user_id, "muted": p.muted, "deafened": p.deafened, "screen": p.screen, "camera": p.camera,
                });
                // прошлые версии программы не умеют принимать звук через сервер
                if !p.conn.media {
                    v["outdated"] = json!(true);
                }
                v
            })
            .collect()
    }

    fn announce_voice(&self, channel_id: i64) -> R<()> {
        if let Some(channel) = self.channel_row(channel_id)? {
            let payload = json!({"t": "voice_state", "channelId": channel_id, "participants": self.participants(channel_id)});
            self.to_channel(&channel, &payload, None)?;
        }
        Ok(())
    }

    fn voice_remove(&self, channel_id: i64, user_id: i64) -> R<()> {
        let entry = {
            let mut rooms = self.rooms.lock().unwrap();
            let Some(room) = rooms.get_mut(&channel_id) else { return Ok(()) };
            let Some(entry) = room.remove(&user_id) else { return Ok(()) };
            if room.is_empty() {
                rooms.remove(&channel_id);
            }
            entry
        };
        entry.conn.set_voice(None);
        self.announce_voice(channel_id)
    }

    pub fn voice_leave(&self, conn: &Conn) -> R<()> {
        if let Some(channel) = conn.voice() {
            self.voice_remove(channel, conn.user_id)?;
        }
        Ok(())
    }

    pub fn voice_busy(&self) -> bool {
        !self.rooms.lock().unwrap().is_empty()
    }

    /// Вытесняет участие того же пользователя с другого соединения.
    fn voice_kick_others(&self, conn: &Conn) -> R<()> {
        let found = {
            let rooms = self.rooms.lock().unwrap();
            rooms.iter().find_map(|(channel_id, room)| {
                room.get(&conn.user_id).filter(|e| e.conn.id != conn.id).map(|e| (*channel_id, e.conn.clone()))
            })
        };
        if let Some((channel_id, other)) = found {
            self.hub.send(&other, &json!({"t": "voice_kicked"}));
            self.voice_remove(channel_id, conn.user_id)?;
        }
        Ok(())
    }

    pub fn voice_join(&self, conn: &Arc<Conn>, channel_id: &Value) -> R<Value> {
        let channel = self.require_channel(conn.user_id, channel_id)?;
        check(channel.str("kind") == "dm" || channel.opt_str("type") == Some("group"), "Здесь нет голосового чата")?;
        self.check_open(&channel, conn.user_id)?;
        if channel.str("kind") == "dm" {
            let bots = self.db.get(
                "SELECT COUNT(*) AS n FROM channel_members m JOIN users u ON u.id = m.user_id WHERE m.channel_id = ? AND u.bot_owner IS NOT NULL",
                p![channel.int("id")],
            )?;
            check(bots.map_or(0, |r| r.int("n")) == 0, "Боту позвонить нельзя: он отвечает только сообщениями")?;
        }
        self.revive(&channel)?;
        self.voice_kick_others(conn)?;
        let id = channel.int("id");
        if channel.str("kind") == "dm" && self.participants(id).is_empty() {
            let name = self.user_row(conn.user_id)?.str("display_name").to_string();
            for peer in self.member_ids(id)?.into_iter().filter(|u| *u != conn.user_id) {
                self.push_user(peer, &format!("{name} звонит вам"), "Нажмите, чтобы ответить", &format!("call-{id}"), &format!("/?chat={id}"));
            }
        }
        if conn.voice() != Some(id) {
            self.voice_leave(conn)?;
            let mut rooms = self.rooms.lock().unwrap();
            rooms.entry(id).or_default().insert(
                conn.user_id,
                Participant { conn: conn.clone(), muted: false, deafened: false, screen: false, camera: false },
            );
            drop(rooms);
            conn.set_voice(Some(id));
        }
        self.announce_voice(id)?;
        Ok(json!({"participants": self.participants(id)}))
    }

    pub fn voice_update(&self, conn: &Conn, request: &Value) -> R<()> {
        let channel = conn.voice();
        {
            let rooms = self.rooms.lock().unwrap();
            let has = channel.map_or(false, |c| rooms.get(&c).map_or(false, |r| r.contains_key(&conn.user_id)));
            check(has, "Вы не в голосовом канале")?;
        }
        for flag in ["muted", "deafened", "screen", "camera"] {
            let v = get(request, flag);
            check(v.is_null() || v.is_boolean(), "Неверное значение")?;
        }
        let channel = channel.unwrap();
        {
            let mut rooms = self.rooms.lock().unwrap();
            if let Some(entry) = rooms.get_mut(&channel).and_then(|r| r.get_mut(&conn.user_id)) {
                if let Some(b) = request.get("muted").and_then(Value::as_bool) { entry.muted = b; }
                if let Some(b) = request.get("deafened").and_then(Value::as_bool) { entry.deafened = b; }
                if let Some(b) = request.get("screen").and_then(Value::as_bool) { entry.screen = b; }
                if let Some(b) = request.get("camera").and_then(Value::as_bool) { entry.camera = b; }
            }
        }
        self.announce_voice(channel)
    }

    pub fn voice_signal(&self, conn: &Conn, to: &Value, data: &Value) -> R<()> {
        let target = as_id(to);
        check(target.map_or(false, |t| t != conn.user_id) && !data.is_null(), "Неверный сигнал")?;
        let target = target.unwrap();
        let other = conn.voice().and_then(|c| self.rooms.lock().unwrap().get(&c).and_then(|r| r.get(&target)).map(|e| e.conn.clone()));
        let other = other.ok_or_else(|| ApiError::new(403, "Собеседник не в вашем голосовом канале"))?;
        self.hub.send(&other, &json!({"t": "signal", "from": conn.user_id, "data": data}));
        Ok(())
    }

    /// Пересылает кадр остальным в комнате, дописав в начало, чей он.
    pub fn voice_relay(&self, conn: &Conn, data: &[u8]) {
        if data.len() <= HEADER || !matches!(data[0], 1 | SCREEN | 3 | CAMERA) {
            return;
        }
        let Some(channel) = conn.voice() else { return };
        let targets: Vec<(i64, Arc<Conn>)> = {
            let rooms = self.rooms.lock().unwrap();
            let Some(room) = rooms.get(&channel) else { return };
            match room.get(&conn.user_id) {
                Some(e) if e.conn.id == conn.id => {}
                _ => return,
            }
            room.iter().map(|(u, p)| (*u, p.conn.clone())).collect()
        };
        let mut packet = Vec::with_capacity(data.len() + 4);
        packet.extend_from_slice(&(conn.user_id as u32).to_be_bytes());
        packet.extend_from_slice(data);
        let packet = Arc::new(packet);
        let max = if data[0] == SCREEN || data[0] == CAMERA { MAX_VIDEO_BACKLOG } else { MAX_AUDIO_BACKLOG };
        for (user_id, target) in targets {
            // прошлая версия программы приняла бы картинку с камеры за звук
            let understands = if data[0] == CAMERA { target.camera } else { target.media };
            if user_id != conn.user_id && understands {
                self.hub.send_binary(&target, &packet, max);
            }
        }
    }

    /// Канал удаляется: освобождаем всех участников. Вызывать до удаления из БД.
    pub fn voice_drop(&self, channel_id: i64) -> R<()> {
        let removed = self.rooms.lock().unwrap().remove(&channel_id);
        if let Some(room) = removed {
            for entry in room.values() {
                entry.conn.set_voice(None);
            }
            self.announce_voice(channel_id)?;
        }
        Ok(())
    }

    /// Человек потерял доступ к этим каналам.
    pub fn voice_expel(&self, user_id: i64, channel_ids: &[i64]) -> R<()> {
        for id in channel_ids {
            self.voice_remove(*id, user_id)?;
        }
        Ok(())
    }

    pub fn voice_snapshot(&self, user_id: i64) -> R<Vec<Value>> {
        let ids: Vec<i64> = self.rooms.lock().unwrap().keys().cloned().collect();
        let mut out = Vec::new();
        for channel_id in ids {
            if let Some(channel) = self.channel_row(channel_id)? {
                if self.can_access(&channel, user_id)? {
                    out.push(json!({"channelId": channel_id, "participants": self.participants(channel_id)}));
                }
            }
        }
        Ok(out)
    }

    /// Звонок прерывается для всех: кто-то из двоих заблокировал другого.
    pub fn voice_close(&self, channel_id: i64) -> R<()> {
        let conns: Vec<Arc<Conn>> = self
            .rooms
            .lock()
            .unwrap()
            .get(&channel_id)
            .map(|r| r.values().map(|e| e.conn.clone()).collect())
            .unwrap_or_default();
        for conn in conns {
            self.hub.send(&conn, &json!({"t": "voice_kicked", "reason": "blocked"}));
        }
        self.voice_drop(channel_id)
    }
}
