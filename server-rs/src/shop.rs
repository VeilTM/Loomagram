//! Магазин: платная галочка и коллекционные подарки с номерами (как NFT, но без блокчейна: хозяин записан в базе сервера).
//! Платит человек сам: картой через ЮKassa или криптой через Crypto Pay (CryptoBot).
//! Ключи платёжных сервисов владелец сервера вносит в меню сервера, пункт «Оплата».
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
    /// Цена в центах доллара.
    pub cents: i64,
    /// Сколько штук всего можно выпустить.
    pub supply: i64,
}

pub const GIFTS: [Gift; 6] = [
    Gift { id: "loopi", name: "Лупи", color: "#6ec9cb", cents: 100, supply: 1000 },
    Gift { id: "nit", name: "Нить", color: "#8b7cf6", cents: 200, supply: 500 },
    Gift { id: "uzel", name: "Узел", color: "#f59e5b", cents: 500, supply: 200 },
    Gift { id: "krylo", name: "Крыло", color: "#5ba6f5", cents: 1000, supply: 100 },
    Gift { id: "korona", name: "Корона", color: "#f5c542", cents: 2500, supply: 25 },
    Gift { id: "genesis", name: "Genesis", color: "#f2f2f2", cents: 10000, supply: 5 },
];

pub const BADGE_CENTS: i64 = 300;
pub const BADGE_DAYS: i64 = 30;
const DAY_MS: i64 = 86_400_000;
const ORDER_LIFETIME_MS: i64 = 3_600_000;
const DEFAULT_RUB_PER_USD: i64 = 100;

fn gift(id: &str) -> Option<&'static Gift> {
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

    fn crypto_on(&self) -> bool {
        self.has("pay_token")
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
            "serial": row.int("serial"),
            "supply": g.map_or(0, |g| g.supply),
            "ownerId": row.int("owner_id"),
            "fromId": row.val("from_id"),
        })
    }

    /// Выдаёт купленное (или подаренное владельцем): галочку на месяц либо подарок со следующим номером.
    pub fn grant(&self, user: i64, from: Option<i64>, kind: &str, item: &str) -> R<()> {
        match kind {
            "badge" => {
                let until = self.user_row(user)?.opt_int("badge_until").unwrap_or(0).max(now_ms()) + BADGE_DAYS * DAY_MS;
                self.db.run("UPDATE users SET badge_until = ? WHERE id = ?", p![until, user])?;
            }
            "gift" => {
                let g = gift(item).ok_or_else(|| ApiError::new(400, "Нет такого подарка"))?;
                let minted = self.db.get("SELECT COALESCE(MAX(serial), 0) AS n FROM gifts_owned WHERE gift = ?", p![g.id])?.map_or(0, |r| r.int("n"));
                check(minted < g.supply, "Этот подарок закончился")?;
                self.db.run(
                    "INSERT INTO gifts_owned (gift, serial, owner_id, from_id, created_at) VALUES (?, ?, ?, ?, ?)",
                    p![g.id, minted + 1, user, from, now_ms()],
                )?;
            }
            _ => return Err(ApiError::new(400, "Неизвестный товар")),
        }
        let _ = self.announce_user(user);
        Ok(())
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
                    json!({"id": g.id, "name": g.name, "color": g.color, "cents": g.cents, "rub": kopecks(g.cents, rate) / 100, "supply": g.supply, "left": (g.supply - taken).max(0)})
                })
                .collect();
            let me = ctx.user_row(uid)?;
            Ok(json!({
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
    } else {
        let found = crypto_call(client, ctx, "getInvoices", json!({"invoice_ids": remote})).await?;
        Ok(match found["items"][0]["status"].as_str().unwrap_or("") {
            "paid" => "paid",
            "expired" => "expired",
            _ => "",
        })
    }
}

/// Фоновая работа: заводит счета для новых заказов, проверяет оплату, выдаёт купленное.
pub async fn run(ctx: Arc<Ctx>) {
    let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(15)).build().expect("http client");
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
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
        assert!(gift("korona").is_some() && gift("nope").is_none());
    }

    #[test]
    fn rubles_follow_the_rate() {
        // 3 доллара по курсу 90 — 270 рублей
        assert_eq!(kopecks(300, 90), 27000);
    }
}
