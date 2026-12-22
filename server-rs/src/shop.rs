//! Магазин: платная галочка и коллекционные подарки с номерами (как NFT, но без блокчейна: хозяин записан в базе сервера).
//! Платить можно переводом на карту владельца: телефон владельца пересылает уведомление банка на сервер (/pay/hook),
//! сервер находит в нём сумму и @ник и выдаёт купленное. ЮKassa и Crypto Pay тоже есть в коде, но выключены, пока не введены их ключи.
use crate::app::Ctx;
use crate::hub::Conn;
use crate::p;
use crate::util::*;
use serde_json::{json, Value};
use std::sync::Arc;

pub struct Gift {
    pub id: &'static str,
    pub name: &'static str,
    pub color: &'static str,
    pub rarity: &'static str,
    /// Цена в центах доллара.
    pub cents: i64,
    /// Сколько штук всего можно выпустить.
    pub supply: i64,
}

pub const GIFTS: [Gift; 6] = [
    Gift { id: "iskra", name: "Искра", color: "#ffb454", rarity: "Обычный", cents: 100, supply: 10000 },
    Gift { id: "pulsar", name: "Пульсар", color: "#4fd1d9", rarity: "Необычный", cents: 200, supply: 5000 },
    Gift { id: "prizma", name: "Призма", color: "#b57cff", rarity: "Редкий", cents: 500, supply: 2000 },
    Gift { id: "kometa", name: "Комета", color: "#5ba6ff", rarity: "Эпический", cents: 1000, supply: 1000 },
    Gift { id: "avrora", name: "Аврора", color: "#46e3a0", rarity: "Легендарный", cents: 2500, supply: 250 },
    Gift { id: "singularnost", name: "Сингулярность", color: "#ff5c8a", rarity: "Мифический", cents: 10000, supply: 50 },
];

pub const BADGE_CENTS: i64 = 300;
pub const BADGE_DAYS: i64 = 30;
const DAY_MS: i64 = 86_400_000;
const ORDER_LIFETIME_MS: i64 = 3_600_000;
const DEFAULT_RUB_PER_USD: i64 = 100;

/// Выдача прямо в базе: так её зовут и сервер, и команды меню (без работающего сервера).
pub fn grant_row(db: &crate::db::Db, user: i64, from: Option<i64>, kind: &str, item: &str) -> R<()> {
    match kind {
        "badge" => {
            let now = db.get("SELECT badge_until FROM users WHERE id = ?", p![user])?.and_then(|r| r.opt_int("badge_until")).unwrap_or(0);
            db.run("UPDATE users SET badge_until = ? WHERE id = ?", p![now.max(now_ms()) + BADGE_DAYS * DAY_MS, user])?;
        }
        "gift" => {
            let g = gift(item).ok_or_else(|| ApiError::new(400, "Нет такого подарка"))?;
            let minted = db.get("SELECT COALESCE(MAX(serial), 0) AS n FROM gifts_owned WHERE gift = ?", p![g.id])?.map_or(0, |r| r.int("n"));
            check(minted < g.supply, "Этот подарок закончился")?;
            db.run("INSERT INTO gifts_owned (gift, serial, owner_id, from_id, created_at) VALUES (?, ?, ?, ?, ?)", p![g.id, minted + 1, user, from, now_ms()])?;
        }
        _ => return Err(ApiError::new(400, "Неизвестный товар")),
    }
    Ok(())
}

/* ---------- перевод на карту ---------- */

static AMOUNT: once_cell::sync::Lazy<regex::Regex> =
    once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?i)(\d[\d \u{a0}\u{202f}]*)(?:[.,](\d{1,2}))?\s*(?:₽|руб|р\b)").unwrap());
static NICK: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"@([A-Za-z0-9_]{3,32})").unwrap());

/// Похоже ли уведомление на входящий перевод (а не на покупку или списание).
pub fn is_incoming(text: &str) -> bool {
    let t = text.to_lowercase();
    let minus = ["списан", "покупка", "оплата ", "снятие", "снят ", "отправлен", "вы перевели", "перевод на карту"];
    let plus = ["поступил", "поступлен", "пополнен", "зачислен", "перевёл вам", "перевел вам", "вам перевели", "получен", "перевод от", "входящий"];
    !minus.iter().any(|m| t.contains(m)) && plus.iter().any(|p| t.contains(p))
}

/// Сумма в рублях (копейки должны быть нулевыми) и ники с «@».
pub fn read_transfer(text: &str) -> Option<(i64, Vec<String>)> {
    let found = AMOUNT.captures(text)?;
    let rub: i64 = found[1].chars().filter(|c| c.is_ascii_digit()).collect::<String>().parse().ok()?;
    if found.get(2).map_or(false, |k| k.as_str().chars().any(|d| d != '0')) {
        return None;
    }
    let nicks = NICK.captures_iter(text).map(|n| n[1].to_lowercase()).collect();
    Some((rub, nicks))
}

/// Что продаётся за такую сумму: (вид, предмет).
pub fn item_for(rub: i64, rate: i64) -> Option<(&'static str, &'static str)> {
    if kopecks(BADGE_CENTS, rate) == rub * 100 {
        return Some(("badge", ""));
    }
    GIFTS.iter().find(|g| kopecks(g.cents, rate) == rub * 100).map(|g| ("gift", g.id))
}

/// Разбирает пересланное уведомление банка и выдаёт купленное. Возвращает, что получилось (для журнала).
pub fn accept_transfer(db: &crate::db::Db, text: &str, rate: i64) -> R<(i64, String)> {
    check(is_incoming(text), "не входящий перевод")?;
    let (rub, nicks) = read_transfer(text).ok_or_else(|| ApiError::new(400, "не нашёл сумму"))?;
    check(!nicks.is_empty(), "в сообщении нет @ника")?;
    let (kind, item) = item_for(rub, rate).ok_or_else(|| ApiError::new(400, &format!("сумма {rub} ₽ не совпадает ни с одной ценой")))?;
    for nick in &nicks {
        if let Some(user) = db.get("SELECT id FROM users WHERE username_lower = ? AND bot_owner IS NULL", p![nick])? {
            grant_row(db, user.int("id"), None, kind, item)?;
            crate::notify::push("💰 Покупка", format!("@{nick}: {}", crate::notify::what(kind, item)));
            return Ok((user.int("id"), format!("выдано @{nick}: {kind} {item}")));
        }
    }
    Err(ApiError::new(404, "такого @ника нет на сервере"))
}

pub(crate) fn gift(id: &str) -> Option<&'static Gift> {
    GIFTS.iter().find(|g| g.id == id)
}

/// Рубли в копейках по курсу, который назначил владелец сервера.
fn kopecks(cents: i64, rub_per_usd: i64) -> i64 {
    cents * rub_per_usd
}

impl Ctx {
    pub fn setting(&self, name: &str) -> Option<String> {
        self.db.get("SELECT value FROM settings WHERE name = ?", p![name]).ok().flatten().map(|r| r.str("value").to_string())
    }

    pub fn set_setting(&self, name: &str, value: &str) -> R<()> {
        if value.is_empty() {
            self.db.run("DELETE FROM settings WHERE name = ?", p![name])?;
        } else {
            self.db.run("INSERT INTO settings (name, value) VALUES (?, ?) ON CONFLICT (name) DO UPDATE SET value = excluded.value", p![name, value])?;
        }
        Ok(())
    }

    fn has(&self, name: &str) -> bool {
        self.setting(name).map_or(false, |v| !v.is_empty())
    }

    fn card_on(&self) -> bool {
        self.has("yk_shop") && self.has("yk_secret")
    }

    fn cryptomus_on(&self) -> bool {
        self.has("crm_merchant") && self.has("crm_key")
    }

    /// Любая криптооплата: Cryptomus или Crypto Pay.
    fn crypto_on(&self) -> bool {
        self.has("pay_token") || self.cryptomus_on()
    }

    /// Что показывать людям вместо кнопок: страница донатов или номер карты.
    fn transfer_target(&self) -> (String, &'static str) {
        match self.setting("da_page").filter(|v| !v.is_empty()) {
            Some(page) => (page, "donation"),
            None => (self.setting("card_number").unwrap_or_default(), "card"),
        }
    }

    fn rub_rate(&self) -> i64 {
        self.setting("rub_rate").and_then(|v| v.parse().ok()).filter(|v| *v > 0).unwrap_or(DEFAULT_RUB_PER_USD)
    }

    /// Сколько экземпляров подарка занято: выпущено и ждёт оплаты.
    fn gift_taken(&self, id: &str) -> R<i64> {
        let minted = self.db.get("SELECT COUNT(*) AS n FROM gifts_owned WHERE gift = ?", p![id])?.map_or(0, |r| r.int("n"));
        let waiting = self
            .db
            .get("SELECT COUNT(*) AS n FROM orders WHERE kind = 'gift' AND item = ? AND status IN ('new', 'pending', 'paid')", p![id])?
            .map_or(0, |r| r.int("n"));
        Ok(minted + waiting)
    }

    fn gift_json(&self, row: &crate::db::Row) -> Value {
        let id = row.str("gift");
        let g = gift(id);
        json!({
            "id": row.int("id"),
            "gift": id,
            "name": g.map_or(id, |g| g.name),
            "color": g.map_or("#888888", |g| g.color),
            "rarity": g.map_or("", |g| g.rarity),
            "serial": row.int("serial"),
            "supply": g.map_or(0, |g| g.supply),
            "ownerId": row.int("owner_id"),
            "fromId": row.val("from_id"),
        })
    }

    /// Выдаёт купленное (или подаренное владельцем): галочку на месяц либо подарок со следующим номером.
    pub fn grant(&self, user: i64, from: Option<i64>, kind: &str, item: &str) -> R<()> {
        grant_row(&self.db, user, from, kind, item)?;
        let _ = self.announce_user(user);
        Ok(())
    }

    /// Уведомление банка с телефона владельца: выдаёт купленное и пишет в журнал, что вышло.
    pub fn take_transfer(&self, text: &str) -> String {
        use sha2::{Digest, Sha256};
        let text: String = text.chars().take(2000).collect();
        // пересылалка может повторить запрос: одно и то же уведомление в одном двухминутном окне считаем раз
        let digest = hex::encode(Sha256::digest(format!("{}|{}", now_ms() / 120_000, text).as_bytes()));
        if self.db.get("SELECT 1 AS x FROM transfers WHERE digest = ?", p![&digest]).ok().flatten().is_some() {
            return "уже было".into();
        }
        let (ok, result) = match accept_transfer(&self.db, &text, self.rub_rate()) {
            Ok((user, said)) => {
                let _ = self.announce_user(user);
                (true, said)
            }
            Err(e) => (false, e.message),
        };
        let _ = self.db.run("INSERT INTO transfers (digest, text, result, ok, created_at) VALUES (?, ?, ?, ?, ?)", p![digest, &text, &result, ok, now_ms()]);
        if !ok && is_incoming(&text) {
            eprintln!("[loomagram] перевод не обработан ({result}): выдайте вручную командой paid в меню сервера");
        }
        result
    }

    fn user_gifts(&self, user: i64) -> R<Vec<Value>> {
        let rows = self.db.all("SELECT * FROM gifts_owned WHERE owner_id = ? ORDER BY id DESC", p![user])?;
        Ok(rows.iter().map(|r| self.gift_json(r)).collect())
    }
}

pub fn handle(ctx: &Arc<Ctx>, conn: &Arc<Conn>, t: &str, req: &Value) -> Option<R<Value>> {
    let uid = conn.user_id;
    Some(match t {
        "shop" => (|| {
            let rate = ctx.rub_rate();
            let gifts: Vec<Value> = GIFTS
                .iter()
                .map(|g| {
                    let taken = ctx.gift_taken(g.id).unwrap_or(0);
                    json!({"id": g.id, "name": g.name, "color": g.color, "cents": g.cents, "rub": kopecks(g.cents, rate) / 100, "rarity": g.rarity, "supply": g.supply, "left": (g.supply - taken).max(0)})
                })
                .collect();
            let me = ctx.user_row(uid)?;
            Ok(json!({
                "transfer": ctx.transfer_target().0,
                "transferKind": ctx.transfer_target().1,
                "nick": me.str("username"),
                "card": ctx.card_on(),
                "crypto": ctx.crypto_on(),
                "gifts": gifts,
                "badge": {"cents": BADGE_CENTS, "rub": kopecks(BADGE_CENTS, rate) / 100, "days": BADGE_DAYS, "until": me.opt_int("badge_until").unwrap_or(0)},
                "mine": ctx.user_gifts(uid)?,
            }))
        })(),

        "user_gifts" => (|| {
            let user = ctx.require_user(get(req, "userId"))?;
            Ok(json!({"gifts": ctx.user_gifts(user.int("id"))?}))
        })(),

        // Создаёт заказ; ссылку на оплату сервер получит от платёжного сервиса за пару секунд (запрос «order»).
        "buy" => (|| {
            let method = get(req, "method").as_str().unwrap_or("");
            check(if method == "card" { ctx.card_on() } else { method == "crypto" && ctx.crypto_on() }, "Этот способ оплаты на сервере не подключён")?;
            // криптой платят через Cryptomus, а если он не подключён, через Crypto Pay
            let method = if method == "crypto" && ctx.cryptomus_on() { "cryptomus" } else { method };
            let kind = get(req, "kind").as_str().unwrap_or("");
            let item = get(req, "item").as_str().unwrap_or("").to_string();
            let target = match as_id(get(req, "toUserId")) {
                Some(id) => ctx.require_user(&json!(id))?.int("id"),
                None => uid,
            };
            check(ctx.user_row(target)?.is_null("bot_owner"), "Боту нельзя ничего дарить")?;
            let cents = match kind {
                "badge" => BADGE_CENTS,
                "gift" => {
                    let g = gift(&item).ok_or_else(|| ApiError::new(400, "Нет такого подарка"))?;
                    check(ctx.gift_taken(g.id)? < g.supply, "Этот подарок закончился")?;
                    g.cents
                }
                _ => return Err(ApiError::new(400, "Неизвестный товар")),
            };
            let (_, id) = ctx.db.run(
                "INSERT INTO orders (user_id, to_user_id, kind, item, cents, provider, rate, status, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, 'new', ?)",
                p![uid, target, kind, &item, cents, method, ctx.rub_rate(), now_ms()],
            )?;
            Ok(json!({"orderId": id}))
        })(),

        // Передарить свой подарок: номер остаётся тем же, меняется только хозяин.
        "transfer_gift" => (|| {
            let gift_row = as_id(get(req, "giftId")).unwrap_or(0);
            let to = ctx.require_user(get(req, "toUserId"))?.int("id");
            check(to != uid, "Это ваш же подарок")?;
            check(ctx.user_row(to)?.is_null("bot_owner"), "Боту нельзя ничего дарить")?;
            check(!ctx.user_row(to)?.flag("banned"), "Этот человек заблокирован")?;
            let moved = ctx.db.run("UPDATE gifts_owned SET owner_id = ?, from_id = ? WHERE id = ? AND owner_id = ?", p![to, uid, gift_row, uid])?;
            check_s(moved.0 == 1, "Этот подарок не ваш", 403)?;
            let _ = ctx.announce_user(to);
            let _ = ctx.announce_user(uid);
            ctx.notice(to, "gift", uid, None, None)?;
            Ok(empty())
        })(),

        "order" => (|| {
            let row = ctx
                .db
                .get("SELECT * FROM orders WHERE id = ? AND user_id = ?", p![as_id(get(req, "orderId")).unwrap_or(0), uid])?
                .ok_or_else(|| ApiError::new(404, "Заказ не найден"))?;
            Ok(json!({"status": row.str("status"), "url": row.opt_str("pay_url").unwrap_or("")}))
        })(),

        // Выдать без оплаты: подарок или галочку на месяц. Только владелец сервера.
        "grant" => (|| {
            check_s(ctx.user_row(uid)?.flag("is_owner"), "Это может только владелец сервера", 403)?;
            let user = ctx.require_user(get(req, "userId"))?.int("id");
            ctx.grant(user, Some(uid), get(req, "kind").as_str().unwrap_or(""), get(req, "item").as_str().unwrap_or(""))?;
            Ok(empty())
        })(),

        "revoke_badge" => (|| {
            check_s(ctx.user_row(uid)?.flag("is_owner"), "Это может только владелец сервера", 403)?;
            let user = ctx.require_user(get(req, "userId"))?.int("id");
            ctx.db.run("UPDATE users SET badge_until = NULL WHERE id = ?", p![user])?;
            let _ = ctx.announce_user(user);
            Ok(empty())
        })(),

        _ => return None,
    })
}

/* ---------- платёжные сервисы ---------- */

async fn crypto_call(client: &reqwest::Client, ctx: &Ctx, method: &str, body: Value) -> Result<Value, String> {
    let base = if ctx.setting("pay_testnet").as_deref() == Some("1") { "https://testnet-pay.crypt.bot/api" } else { "https://pay.crypt.bot/api" };
    let reply: Value = client
        .post(format!("{base}/{method}"))
        .header("Crypto-Pay-API-Token", ctx.setting("pay_token").unwrap_or_default())
        .json(&body)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    if reply["ok"].as_bool() == Some(true) { Ok(reply["result"].clone()) } else { Err(reply["error"].to_string()) }
}

async fn card_call(client: &reqwest::Client, ctx: &Ctx, path: &str, body: Option<(String, Value)>) -> Result<Value, String> {
    let (shop, secret) = (ctx.setting("yk_shop").unwrap_or_default(), ctx.setting("yk_secret").unwrap_or_default());
    let url = format!("https://api.yookassa.ru/v3/{path}");
    let request = match body {
        // ключ идемпотентности: повтор запроса не заведёт второй платёж
        Some((key, json)) => client.post(url).header("Idempotence-Key", key).json(&json),
        None => client.get(url),
    };
    let reply: Value = request.basic_auth(shop, Some(secret)).send().await.map_err(|e| e.to_string())?.json().await.map_err(|e| e.to_string())?;
    if reply["type"] == "error" { Err(format!("{} {}", reply["code"], reply["description"])) } else { Ok(reply) }
}

/// Cryptomus подписывает запросы так: md5(base64(тело) + ключ).
async fn cryptomus_call(client: &reqwest::Client, ctx: &Ctx, path: &str, body: Value) -> Result<Value, String> {
    use base64::Engine;
    use md5::{Digest, Md5};
    let text = body.to_string();
    let key = ctx.setting("crm_key").unwrap_or_default();
    let sign = hex::encode(Md5::digest(format!("{}{}", base64::engine::general_purpose::STANDARD.encode(&text), key).as_bytes()));
    let reply: Value = client
        .post(format!("https://api.cryptomus.com/v1/{path}"))
        .header("merchant", ctx.setting("crm_merchant").unwrap_or_default())
        .header("sign", sign)
        .header("Content-Type", "application/json")
        .body(text)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    if reply["state"].as_i64() == Some(0) { Ok(reply["result"].clone()) } else { Err(reply.to_string()) }
}

fn what(order: &crate::db::Row) -> String {
    if order.str("kind") == "badge" { "Галочка Loomagram на месяц".to_string() } else { format!("Подарок «{}»", gift(order.str("item")).map_or("", |g| g.name)) }
}

/// Заводит счёт у платёжного сервиса: (его номер, ссылка на оплату).
async fn open_invoice(client: &reqwest::Client, ctx: &Ctx, order: &crate::db::Row) -> Result<(String, String), String> {
    let id = order.int("id");
    if order.str("provider") == "card" {
        let rub = kopecks(order.int("cents"), order.int("rate").max(1));
        let body = json!({
            "amount": {"value": format!("{}.{:02}", rub / 100, rub % 100), "currency": "RUB"},
            "capture": true,
            "confirmation": {"type": "redirect", "return_url": "https://loomagram.site"},
            "description": what(order),
            "metadata": {"order": id},
        });
        let reply = card_call(client, ctx, "payments", Some((format!("loomagram-{id}"), body))).await?;
        let url = reply["confirmation"]["confirmation_url"].as_str().ok_or("нет ссылки на оплату")?.to_string();
        Ok((reply["id"].as_str().unwrap_or("").to_string(), url))
    } else if order.str("provider") == "cryptomus" {
        let body = json!({
            "amount": format!("{}.{:02}", order.int("cents") / 100, order.int("cents") % 100),
            "currency": "USD",
            "order_id": format!("loomagram-{id}"),
            "lifetime": 3600,
        });
        let result = cryptomus_call(client, ctx, "payment", body).await?;
        let url = result["url"].as_str().ok_or("нет ссылки на оплату")?.to_string();
        Ok((result["uuid"].as_str().unwrap_or("").to_string(), url))
    } else {
        let body = json!({
            "currency_type": "fiat", "fiat": "USD",
            "amount": format!("{}.{:02}", order.int("cents") / 100, order.int("cents") % 100),
            "description": what(order), "payload": id.to_string(), "expires_in": 3600, "allow_comments": false,
        });
        let invoice = crypto_call(client, ctx, "createInvoice", body).await?;
        let url = ["bot_invoice_url", "pay_url", "web_app_invoice_url"].iter().find_map(|k| invoice[*k].as_str()).ok_or("нет ссылки на оплату")?.to_string();
        Ok((invoice["invoice_id"].to_string(), url))
    }
}

/// «paid», «expired» или пусто, если платёж ещё в ожидании.
async fn invoice_state(client: &reqwest::Client, ctx: &Ctx, order: &crate::db::Row) -> Result<&'static str, String> {
    let remote = order.str("invoice");
    if order.str("provider") == "card" {
        let reply = card_call(client, ctx, &format!("payments/{remote}"), None).await?;
        Ok(match reply["status"].as_str().unwrap_or("") {
            "succeeded" => "paid",
            "canceled" => "expired",
            _ => "",
        })
    } else if order.str("provider") == "cryptomus" {
        let result = cryptomus_call(client, ctx, "payment/info", json!({ "uuid": remote })).await?;
        Ok(match result["payment_status"].as_str().unwrap_or("") {
            "paid" | "paid_over" => "paid",
            "cancel" | "fail" | "system_fail" => "expired",
            _ => "",
        })
    } else {
        let found = crypto_call(client, ctx, "getInvoices", json!({"invoice_ids": remote})).await?;
        Ok(match found["items"][0]["status"].as_str().unwrap_or("") {
            "paid" => "paid",
            "expired" => "expired",
            _ => "",
        })
    }
}

/// DonationAlerts: список донатов страницы владельца. Донат с суммой по цене и @ником в сообщении выдаёт покупку.
async fn poll_donations(client: &reqwest::Client, ctx: &Ctx) -> Result<(), String> {
    let token = ctx.setting("da_token").unwrap_or_default();
    let reply: Value = client
        .get("https://www.donationalerts.com/api/v1/alerts/donations")
        .bearer_auth(token)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let list = reply["data"].as_array().ok_or_else(|| reply.to_string())?;
    // первый опрос только запоминает старые донаты, чтобы не выдать по ним задним числом
    let first = ctx.setting("da_primed").is_none();
    let _g = ctx.lock();
    for donation in list.iter().rev() {
        let id = donation["id"].as_i64().unwrap_or(0);
        let digest = format!("da:{id}");
        if id == 0 || ctx.db.get("SELECT 1 AS x FROM transfers WHERE digest = ?", p![&digest]).ok().flatten().is_some() {
            continue;
        }
        let amount = donation["amount_in_user_currency"].as_f64().or_else(|| donation["amount"].as_f64()).unwrap_or(0.0);
        let text = format!("Поступление {} ₽ от DonationAlerts. Сообщение: {}", amount.round() as i64, donation["message"].as_str().unwrap_or(""));
        let (ok, result) = if first {
            (false, "старый донат, пропущен".to_string())
        } else {
            match accept_transfer(&ctx.db, &text, ctx.rub_rate()) {
                Ok((user, said)) => {
                    let _ = ctx.announce_user(user);
                    (true, said)
                }
                Err(e) => (false, e.message),
            }
        };
        let _ = ctx.db.run("INSERT INTO transfers (digest, text, result, ok, created_at) VALUES (?, ?, ?, ?, ?)", p![digest, &text, &result, ok, now_ms()]);
    }
    if first {
        ctx.set_setting("da_primed", "1").map_err(|e| e.message)?;
    }
    Ok(())
}

/// Фоновая работа: заводит счета для новых заказов, проверяет оплату, выдаёт купленное.
pub async fn run(ctx: Arc<Ctx>) {
    let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(15)).build().expect("http client");
    let mut round = 0u32;
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        round = round.wrapping_add(1);
        if round % 5 == 0 && ctx.has("da_token") {
            if let Err(e) = poll_donations(&client, &ctx).await {
                eprintln!("[loomagram] DonationAlerts: {e}");
            }
        }
        if !ctx.card_on() && !ctx.crypto_on() {
            continue;
        }
        let orders = {
            let _g = ctx.lock();
            let _ = ctx.db.run("UPDATE orders SET status = 'expired' WHERE status IN ('new', 'pending') AND created_at < ?", p![now_ms() - ORDER_LIFETIME_MS]);
            ctx.db.all("SELECT * FROM orders WHERE status IN ('new', 'pending') ORDER BY id LIMIT 50", p![]).unwrap_or_default()
        };
        for order in orders {
            let id = order.int("id");
            if order.str("status") == "new" {
                match open_invoice(&client, &ctx, &order).await {
                    Ok((invoice, url)) => {
                        let _g = ctx.lock();
                        let _ = ctx.db.run("UPDATE orders SET status = 'pending', invoice = ?, pay_url = ? WHERE id = ?", p![invoice, url, id]);
                    }
                    Err(e) => {
                        eprintln!("[loomagram] оплата, заказ {id}: {e}");
                        let _g = ctx.lock();
                        let _ = ctx.db.run("UPDATE orders SET status = 'failed' WHERE id = ?", p![id]);
                    }
                }
                continue;
            }
            let Ok(state) = invoice_state(&client, &ctx, &order).await else { continue };
            let _g = ctx.lock();
            if state == "paid" {
                // сначала помечаем, потом выдаём: повторная проверка не выдаст дважды
                if ctx.db.run("UPDATE orders SET status = 'paid' WHERE id = ? AND status = 'pending'", p![id]).map_or(0, |r| r.0) == 1 {
                    let result = ctx.grant(order.int("to_user_id"), Some(order.int("user_id")), order.str("kind"), order.str("item"));
                    if result.is_ok() {
                        let name = ctx.user_row(order.int("to_user_id")).map(|r| r.str("username").to_string()).unwrap_or_default();
                        crate::notify::push("💰 Покупка", format!("@{name}: {}", crate::notify::what(order.str("kind"), order.str("item"))));
                    } else {
                        crate::notify::push("⚠️ Оплата без выдачи", format!("Заказ {id} оплачен, но выдать не вышло. Загляните в журнал."));
                    }
                    if let Err(e) = &result {
                        eprintln!("[loomagram] оплачен заказ {id}, но выдать не вышло: {} — верните деньги вручную", e.message);
                    }
                    let _ = ctx.db.run("UPDATE orders SET status = ? WHERE id = ?", p![if result.is_ok() { "done" } else { "paid_problem" }, id]);
                }
            } else if state == "expired" {
                let _ = ctx.db.run("UPDATE orders SET status = 'expired' WHERE id = ?", p![id]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_is_sane() {
        assert!(GIFTS.iter().all(|g| g.cents > 0 && g.supply > 0));
        let mut ids: Vec<_> = GIFTS.iter().map(|g| g.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), GIFTS.len());
        assert!(gift("avrora").is_some() && gift("nope").is_none());
    }

    #[test]
    fn transfer_notifications_are_understood() {
        let ok = "Поступление 300 ₽ от Ивана И. Сообщение: @krix_mark";
        assert!(is_incoming(ok));
        assert_eq!(read_transfer(ok), Some((300, vec!["krix_mark".to_string()])));
        assert_eq!(read_transfer("Иван перевёл вам 1 000,00 руб. с комментарием @Nick_1"), Some((1000, vec!["nick_1".to_string()])));
        assert_eq!(read_transfer("перевёл вам 300,50 ₽ @nick"), None);
        assert!(!is_incoming("Покупка 300 ₽ в магазине, @nick"));
        assert!(!is_incoming("Списание 300 ₽"));
        assert_eq!(item_for(300, 100), Some(("badge", "")));
        assert_eq!(item_for(2500, 100), Some(("gift", "avrora")));
        assert_eq!(item_for(301, 100), None);
    }

    #[test]
    fn rubles_follow_the_rate() {
        // 3 доллара по курсу 90 — 270 рублей
        assert_eq!(kopecks(300, 90), 27000);
    }
}
