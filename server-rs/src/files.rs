//! Файлы: загрузка потоком, выдача с Range, учёт ссылок.
use crate::app::Ctx;
use crate::db::Row;
use crate::p;
use crate::util::*;
use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::Response;
use futures_util::StreamExt;
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Value};
use std::path::Path;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

pub const MAX_FILE: u64 = 50 * 1024 * 1024;
const DAILY_PER_USER: i64 = 500 * 1024 * 1024;
const TOTAL_STORAGE: i64 = 5 * 1024 * 1024 * 1024;
static INLINE: Lazy<Regex> = Lazy::new(|| {
    // список поимённый: тип присылает загружающий, а «video/что-угодно+xml» браузер открыл бы как страницу с чужим скриптом
    Regex::new(r"^(image/(png|jpeg|gif|webp|bmp|avif|x-icon|vnd\.microsoft\.icon)|audio/(mpeg|mp3|mp4|ogg|opus|webm|wav|x-wav|aac|x-m4a|flac)|video/(mp4|webm|ogg|quicktime|x-matroska|x-msvideo))$").unwrap()
});
static RASTER: Lazy<Regex> = Lazy::new(|| Regex::new(r"^image/(png|jpeg|gif|webp|bmp|avif)$").unwrap());
static MIME: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[a-z0-9!#$&^_.+-]{1,64}/[a-z0-9!#$&^_.+-]{1,100}$").unwrap());
static ID: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[0-9a-f]{32}$").unwrap());

fn file_name(header: Option<&HeaderValue>) -> R<String> {
    let raw = header.and_then(|h| h.to_str().ok()).unwrap_or("");
    let decoded = urlencoding::decode(raw).map_err(|_| ApiError::new(400, "Неверное имя файла"))?.into_owned();
    use unicode_normalization::UnicodeNormalization;
    let mut name: String = decoded
        .nfc()
        .filter(|c| !matches!(*c as u32, 0..=0x1F | 0x7F..=0x9F | 0x202A..=0x202E | 0x2066..=0x2069))
        .map(|c| if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    name = name.trim().to_string();
    if ulen(&name) > 200 {
        let ext: String = Path::new(&name).extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        let ext = clip(&ext, 16);
        name = format!("{}{}", clip(&name, 200 - ulen(&ext)), ext);
    }
    Ok(if name.is_empty() || name == "." || name == ".." { "file".into() } else { name })
}

fn mime_type(header: Option<&HeaderValue>) -> String {
    let raw = header.and_then(|h| h.to_str().ok()).unwrap_or("");
    let mime = raw.split(';').next().unwrap_or("").trim().to_lowercase();
    if MIME.is_match(&mime) { mime } else { "application/octet-stream".into() }
}

fn parse_range(header: Option<&str>, size: u64) -> Option<Result<(u64, u64), ()>> {
    let h = header?.strip_prefix("bytes=")?;
    let (a, b) = h.split_once('-')?;
    if !a.chars().all(|c| c.is_ascii_digit()) || !b.chars().all(|c| c.is_ascii_digit()) || (a.is_empty() && b.is_empty()) {
        return None;
    }
    let mut end = size.saturating_sub(1);
    let start;
    if !a.is_empty() {
        start = a.parse::<u64>().ok()?;
        if !b.is_empty() {
            let e = b.parse::<u64>().ok()?;
            if e < start {
                return None;
            }
            end = end.min(e);
        }
    } else {
        let n = b.parse::<u64>().ok()?;
        start = if n == 0 { size } else { size.saturating_sub(n) };
    }
    Some(if start >= size { Err(()) } else { Ok((start, end)) })
}

fn disposition(kind: &str, name: &str) -> String {
    let ascii: String = name.chars().map(|c| if (' '..='~').contains(&c) && !matches!(c, '"' | '\\' | '%') { c } else { '_' }).collect();
    let mut encoded = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'!' | b'~') {
            encoded.push(b as char);
        } else {
            encoded.push_str(&format!("%{b:02X}"));
        }
    }
    format!("{kind}; filename=\"{ascii}\"; filename*=UTF-8''{encoded}")
}

impl Ctx {
    pub fn files_init(&self) {
        let _ = std::fs::create_dir_all(&self.files_dir);
        if let Ok(entries) = std::fs::read_dir(&self.files_dir) {
            for entry in entries.flatten() {
                if entry.file_name().to_string_lossy().ends_with(".part") {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
    }

    fn precheck_upload(&self, user: &Row, headers: &HeaderMap) -> R<()> {
        check_s(self.uploads.hit(&user.int("id").to_string()), "Слишком много загрузок, подождите минуту", 429)?;
        let len = headers.get(header::CONTENT_LENGTH).and_then(|h| h.to_str().ok()).and_then(|s| s.parse::<u64>().ok());
        check_s(!len.map_or(false, |l| l > MAX_FILE), "Файл больше 50 МБ", 413)?;
        if !user.flag("is_owner") {
            let day = self
                .db
                .get(
                    "SELECT COALESCE(SUM(size), 0) AS n FROM files WHERE user_id = ? AND created_at > ?",
                    p![user.int("id"), now_ms() - 24 * 60 * 60 * 1000],
                )?
                .map_or(0, |r| r.int("n"));
            check_s(day < DAILY_PER_USER, "Дневной лимит загрузок исчерпан (500 МБ)", 413)?;
            let all = self.db.get("SELECT COALESCE(SUM(size), 0) AS n FROM files", p![])?.map_or(0, |r| r.int("n"));
            check_s(all < TOTAL_STORAGE, "На сервере закончилось место для файлов", 413)?;
        }
        Ok(())
    }

    pub async fn upload(&self, user: Row, headers: &HeaderMap, body: Body) -> R<Value> {
        let checked = {
            let _g = self.lock();
            self.precheck_upload(&user, headers)
        };
        if let Err(e) = checked {
            drain(body).await; // иначе клиент увидит обрыв вместо ответа
            return Err(e);
        }
        let name = file_name(headers.get("x-file-name"))?;
        let mime = mime_type(headers.get(header::CONTENT_TYPE));
        let id = random_hex(16);
        let temp = self.files_dir.join(format!("{id}.part"));
        let size = match receive(body, &temp).await {
            Ok(size) => size,
            Err(e) => {
                let _ = tokio::fs::remove_file(&temp).await;
                return Err(e);
            }
        };
        let done = {
            let _g = self.lock();
            std::fs::rename(&temp, self.files_dir.join(&id)).map_err(ApiError::from).and_then(|_| {
                self.db
                    .run(
                        "INSERT INTO files (id, user_id, name, size, mime, created_at) VALUES (?, ?, ?, ?, ?, ?)",
                        p![&id, user.int("id"), &name, size as i64, &mime, now_ms()],
                    )
                    .map(|_| ())
            })
        };
        if let Err(e) = done {
            let _ = tokio::fs::remove_file(&temp).await;
            let _ = tokio::fs::remove_file(self.files_dir.join(&id)).await;
            return Err(e);
        }
        Ok(json!({"file": {"id": id, "name": name, "size": size, "mime": mime}}))
    }

    pub async fn download(&self, method: &Method, headers: &HeaderMap, id: &str) -> R<Response> {
        let row = if ID.is_match(id) {
            let _g = self.lock();
            self.db.get("SELECT * FROM files WHERE id = ?", p![id])?
        } else {
            None
        };
        let row = row.ok_or_else(|| ApiError::new(404, "Файл не найден"))?;
        let full = self.files_dir.join(row.str("id"));
        let meta = tokio::fs::metadata(&full).await.map_err(|_| ApiError::new(404, "Файл не найден"))?;
        let size = meta.len();
        let inline = INLINE.is_match(row.str("mime"));
        let mut builder = Response::builder()
            .header(header::CONTENT_TYPE, if inline { row.str("mime").to_string() } else { "application/octet-stream".into() })
            .header(header::CONTENT_DISPOSITION, disposition(if inline { "inline" } else { "attachment" }, row.str("name")))
            .header("X-Content-Type-Options", "nosniff")
            .header("Cross-Origin-Resource-Policy", "cross-origin")
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CACHE_CONTROL, "private, max-age=31536000, immutable");
        // даже если браузер откроет файл отдельной вкладкой, в нём не выполнится ни один скрипт
        let policy = if inline { "default-src 'none'; img-src 'self' data:; media-src 'self'; style-src 'unsafe-inline'; sandbox" } else { "default-src 'none'; sandbox" };
        builder = builder.header("Content-Security-Policy", policy);
        let range = parse_range(headers.get(header::RANGE).and_then(|h| h.to_str().ok()), size);
        let (status, start, length) = match range {
            Some(Err(())) => {
                return Ok(builder
                    .status(StatusCode::RANGE_NOT_SATISFIABLE)
                    .header(header::CONTENT_RANGE, format!("bytes */{size}"))
                    .header(header::CONTENT_LENGTH, 0)
                    .body(Body::empty())
                    .unwrap())
            }
            Some(Ok((s, e))) => {
                builder = builder.header(header::CONTENT_RANGE, format!("bytes {s}-{e}/{size}"));
                (StatusCode::PARTIAL_CONTENT, s, e - s + 1)
            }
            None => (StatusCode::OK, 0, size),
        };
        builder = builder.status(status).header(header::CONTENT_LENGTH, length);
        if method == Method::HEAD || size == 0 {
            return Ok(builder.body(Body::empty()).unwrap());
        }
        let mut file = tokio::fs::File::open(&full).await.map_err(|_| ApiError::new(404, "Файл не найден"))?;
        file.seek(std::io::SeekFrom::Start(start)).await?;
        let stream = futures_util::stream::try_unfold(file.take(length), |mut r| async move {
            let mut buf = vec![0u8; 64 * 1024];
            let n = r.read(&mut buf).await?;
            if n == 0 {
                return Ok::<_, std::io::Error>(None);
            }
            buf.truncate(n);
            Ok(Some((bytes::Bytes::from(buf), r)))
        });
        Ok(builder.body(Body::from_stream(stream)).unwrap())
    }

    /// Свой загруженный файл или ошибка.
    pub fn require_own(&self, user_id: i64, file_id: &Value) -> R<Row> {
        let row = match file_id.as_str() {
            Some(id) => self.db.get("SELECT * FROM files WHERE id = ? AND user_id = ?", p![id, user_id])?,
            None => None,
        };
        row.ok_or_else(|| ApiError::new(404, "Файл не найден"))
    }

    pub fn require_avatar(&self, user_id: i64, file_id: &Value) -> R<()> {
        check(RASTER.is_match(self.require_own(user_id, file_id)?.str("mime")), "Аватар должен быть картинкой")
    }

    /// Для истории годится то, что браузер покажет сам: фото или видео.
    pub fn require_story_media(&self, user_id: i64, file_id: &Value) -> R<Row> {
        let file = self.require_own(user_id, file_id)?;
        let mime = file.str("mime");
        check(RASTER.is_match(mime) || (mime.starts_with("video/") && INLINE.is_match(mime)), "В историю можно добавить только фото или видео")?;
        Ok(file)
    }

    /// Освобождает файлы, на которые больше не ссылаются ни сообщения, ни аватары.
    pub fn remove_unused(&self, file_ids: &[Option<String>]) -> R<()> {
        let mut seen = std::collections::HashSet::new();
        for id in file_ids.iter().flatten() {
            if !seen.insert(id.clone()) {
                continue;
            }
            let used = self.db.get(
                "SELECT 1 AS x FROM messages WHERE file_id = ?1
                 UNION ALL SELECT 1 FROM users WHERE avatar_file_id = ?1
                 UNION ALL SELECT 1 FROM stories WHERE file_id = ?1
                 UNION ALL SELECT 1 FROM stickers WHERE file_id = ?1
                 UNION ALL SELECT 1 FROM scheduled WHERE json_extract(data, '$.fileId') = ?1 LIMIT 1",
                p![id],
            )?;
            if used.is_some() {
                continue;
            }
            if let Some(row) = self.db.get("SELECT * FROM files WHERE id = ?", p![id])? {
                self.db.run("DELETE FROM files WHERE id = ?", p![row.str("id")])?;
                let _ = std::fs::remove_file(self.files_dir.join(row.str("id")));
            }
        }
        Ok(())
    }
}

/// Пишет тело запроса в файл. При превышении лимита загрузка обрывается.
async fn receive(body: Body, target: &Path) -> R<u64> {
    let mut out = tokio::fs::OpenOptions::new().write(true).create_new(true).open(target).await?;
    let mut stream = body.into_data_stream();
    let mut size: u64 = 0;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| ApiError::new(400, "Загрузка прервана"))?;
        size += chunk.len() as u64;
        if size > MAX_FILE {
            // остаток читаем и выбрасываем, иначе клиент увидит обрыв вместо ответа 413
            while size < MAX_FILE * 4 {
                match stream.next().await {
                    Some(Ok(rest)) => size += rest.len() as u64,
                    _ => break,
                }
            }
            return Err(ApiError::new(413, "Файл больше 50 МБ"));
        }
        out.write_all(&chunk).await?;
    }
    out.flush().await?;
    Ok(size)
}

/// Дочитывает и выбрасывает тело запроса (не больше разумного предела).
async fn drain(body: Body) {
    let mut stream = body.into_data_stream();
    let mut size: u64 = 0;
    while let Some(Ok(chunk)) = stream.next().await {
        size += chunk.len() as u64;
        if size > MAX_FILE * 4 {
            break;
        }
    }
}

#[cfg(test)]
mod inline_tests {
    use super::INLINE;

    #[test]
    fn only_real_media_opens_in_the_browser() {
        for ok in ["image/png", "video/mp4", "video/webm", "audio/ogg", "audio/mpeg"] {
            assert!(INLINE.is_match(ok), "{ok}");
        }
        for bad in ["video/x+xml", "audio/x+xml", "video/xhtml+xml", "image/svg+xml", "text/html", "application/xhtml+xml", "video/html"] {
            assert!(!INLINE.is_match(bad), "{bad}");
        }
    }
}
