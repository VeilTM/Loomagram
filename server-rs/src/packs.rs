//! Свои наборы стикеров. В сообщении такой стикер — буква f и номер файла: клиент сразу знает, что показать.
use crate::app::Ctx;
use crate::db::Row;
use crate::hub::Conn;
use crate::p;
use crate::util::*;
use serde_json::{json, Value};
use std::sync::Arc;

const MAX_PACKS: i64 = 10;
const MAX_ITEMS: usize = 30;
const MAX_BYTES: i64 = 512 * 1024;

/// Номер файла из имени стикера.
pub fn file_of(sticker: &str) -> Option<&str> {
    sticker.strip_prefix('f').filter(|id| id.len() == 32 && id.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')))
}

impl Ctx {
    pub fn sticker_exists(&self, sticker: &str) -> R<bool> {
        match file_of(sticker) {
            Some(file) => Ok(self.db.get("SELECT 1 AS x FROM stickers WHERE file_id = ?", p![file])?.is_some()),
            None => Ok(false),
        }
    }

    fn pack_json(&self, pack: &Row, uid: i64) -> R<Value> {
        let id = pack.int("id");
        let items: Vec<Value> = self.db.all("SELECT file_id FROM stickers WHERE pack_id = ? ORDER BY id", p![id])?.iter().map(|r| r.val("file_id")).collect();
        let added = self.db.get("SELECT 1 AS x FROM sticker_subs WHERE user_id = ? AND pack_id = ?", p![uid, id])?.is_some();
        Ok(json!({"id": id, "title": pack.str("title"), "ownerId": pack.int("owner_id"), "items": items, "added": added}))
    }

    fn pack_row(&self, id: &Value) -> R<Row> {
        let row = match as_id(id) {
            Some(id) => self.db.get("SELECT * FROM sticker_packs WHERE id = ?", p![id])?,
            None => None,
        };
        row.ok_or_else(|| ApiError::new(404, "Набор не найден"))
    }

    fn own_pack(&self, uid: i64, id: &Value) -> R<Row> {
        let pack = self.pack_row(id)?;
        check_s(pack.int("owner_id") == uid, "Это чужой набор", 403)?;
        Ok(pack)
    }

    fn fill_pack(&self, uid: i64, pack: i64, files: &Value) -> R<()> {
        let files = files.as_array().filter(|f| !f.is_empty() && f.len() <= MAX_ITEMS).ok_or_else(|| ApiError::new(400, "В наборе от 1 до 30 стикеров"))?;
        let have = self.db.get("SELECT COUNT(*) AS n FROM stickers WHERE pack_id = ?", p![pack])?.map_or(0, |r| r.int("n"));
        check(have as usize + files.len() <= MAX_ITEMS, "В наборе от 1 до 30 стикеров")?;
        for file in files {
            self.require_avatar(uid, file).map_err(|_| ApiError::new(400, "Стикер должен быть картинкой"))?;
            let row = self.require_own(uid, file)?;
            check(row.int("size") <= MAX_BYTES, "Стикер больше 512 КБ")?;
            self.db.run("INSERT OR IGNORE INTO stickers (pack_id, file_id) VALUES (?, ?)", p![pack, row.str("id")])?;
        }
        Ok(())
    }
}

pub fn handle(ctx: &Arc<Ctx>, conn: &Arc<Conn>, t: &str, req: &Value) -> Option<R<Value>> {
    let uid = conn.user_id;
    Some(match t {
        "packs" => (|| {
            let rows = ctx.db.all(
                "SELECT p.* FROM sticker_packs p JOIN sticker_subs s ON s.pack_id = p.id AND s.user_id = ? ORDER BY s.rowid DESC",
                p![uid],
            )?;
            Ok(json!({"packs": rows.iter().map(|r| ctx.pack_json(r, uid)).collect::<R<Vec<Value>>>()?}))
        })(),
        "pack_create" => (|| {
            let title = clean_name(get(req, "title"), 32, "Название набора: от 1 до 32 символов")?;
            let own = ctx.db.get("SELECT COUNT(*) AS n FROM sticker_packs WHERE owner_id = ?", p![uid])?.map_or(0, |r| r.int("n"));
            check(own < MAX_PACKS, "Можно создать не больше 10 наборов")?;
            let id = ctx.db.tx(|| {
                let (_, id) = ctx.db.run("INSERT INTO sticker_packs (owner_id, title, created_at) VALUES (?, ?, ?)", p![uid, title, now_ms()])?;
                ctx.fill_pack(uid, id, get(req, "files"))?;
                ctx.db.run("INSERT INTO sticker_subs (user_id, pack_id) VALUES (?, ?)", p![uid, id])?;
                Ok(id)
            })?;
            Ok(json!({"pack": ctx.pack_json(&ctx.pack_row(&json!(id))?, uid)?}))
        })(),
        "pack_add" => (|| {
            let pack = ctx.own_pack(uid, get(req, "id"))?;
            ctx.db.tx(|| ctx.fill_pack(uid, pack.int("id"), get(req, "files")))?;
            Ok(json!({"pack": ctx.pack_json(&pack, uid)?}))
        })(),
        // Набор исчезает у всех вместе с картинками: в старых сообщениях останется подпись «Стикер удалён».
        "pack_delete" => (|| {
            let pack = ctx.own_pack(uid, get(req, "id"))?;
            let files: Vec<Option<String>> =
                ctx.db.all("SELECT file_id FROM stickers WHERE pack_id = ?", p![pack.int("id")])?.iter().map(|r| r.opt_str("file_id").map(String::from)).collect();
            ctx.db.run("DELETE FROM sticker_packs WHERE id = ?", p![pack.int("id")])?;
            ctx.remove_unused(&files)?;
            Ok(empty())
        })(),
        "pack_follow" => (|| {
            let pack = ctx.pack_row(get(req, "id"))?;
            if get(req, "value") == &json!(true) {
                ctx.db.run("INSERT OR IGNORE INTO sticker_subs (user_id, pack_id) VALUES (?, ?)", p![uid, pack.int("id")])?;
            } else {
                ctx.db.run("DELETE FROM sticker_subs WHERE user_id = ? AND pack_id = ?", p![uid, pack.int("id")])?;
            }
            Ok(json!({"pack": ctx.pack_json(&pack, uid)?}))
        })(),
        // Набор, из которого стикер в сообщении.
        "pack_of" => (|| {
            let file = file_of(get(req, "sticker").as_str().unwrap_or("")).unwrap_or("");
            let pack = ctx.db.get("SELECT p.* FROM sticker_packs p JOIN stickers s ON s.pack_id = p.id WHERE s.file_id = ?", p![file])?;
            Ok(json!({"pack": ctx.pack_json(&pack.ok_or_else(|| ApiError::new(404, "Этот набор удалён"))?, uid)?}))
        })(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn sticker_names_carry_the_file() {
        let id = "0123456789abcdef0123456789abcdef";
        assert_eq!(super::file_of(&format!("f{id}")), Some(id));
        for bad in ["hello", "f", "f0123", "f0123456789ABCDEF0123456789abcdef", "f../../etc/passwd/0123456789abcde", "fun"] {
            assert_eq!(super::file_of(bad), None, "{bad}");
        }
    }
}
