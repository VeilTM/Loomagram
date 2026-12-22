//! Запросы клиента по WebSocket: каждый модуль отвечает за свою часть и возвращает None на чужое имя.
use crate::app::Ctx;
use crate::hub::Conn;
use crate::util::*;
use serde_json::Value;
use std::sync::Arc;

pub mod bots;
pub mod channels;
pub mod messages;
pub mod moderation;
pub mod staff;

pub const NAMES: &[&str] = &[
    "scheduled", "unschedule", "vote", "history", "media", "send", "forward", "edit", "delete", "react", "typing", "read", "search",
    "create_chat", "find_chats", "join_chat", "join_invite", "chat_invite", "set_private", "set_feed", "set_chat_admin", "leave_chat",
    "delete_channel", "open_dm", "clear_dm", "set_block", "pin", "set_prefs", "e2e_publish", "e2e_escrow_get", "e2e_escrow_put",
    "set_profile", "ban", "unban", "report", "support_history", "support_send", "admin_overview", "admin_report", "admin_thread",
    "admin_reply", "admin_close", "set_assistant", "set_admin", "delete_user", "create_bot", "my_bots", "bot_token", "delete_bot", "add_bot", "set_bot_info", "set_commands",
    "shop", "user_gifts", "transfer_gift", "buy", "order", "grant", "revoke_badge", "redeem",
    "sessions", "session_drop", "delete_me", "packs", "pack_create", "pack_add", "pack_delete", "pack_follow", "pack_of", "viewed", "repost", "suggest",
    "active", "push_key", "push_add", "push_remove", "notices", "notices_seen", "referral", "share",
    "comments", "comment_add", "comment_delete", "comment_like", "feed", "post", "page_info", "page_create",
    "stories", "story_post", "story_view", "story_views", "story_delete",
    "voice_join", "voice_leave", "voice_update", "signal", "ping",
];

pub fn dispatch(ctx: &Arc<Ctx>, conn: &Arc<Conn>, t: &str, req: &Value) -> Option<R<Value>> {
    if let Some(r) = messages::handle(ctx, conn, t, req) {
        return Some(r);
    }
    if let Some(r) = channels::handle(ctx, conn, t, req) {
        return Some(r);
    }
    if let Some(r) = moderation::handle(ctx, conn, t, req) {
        return Some(r);
    }
    if let Some(r) = staff::handle(ctx, conn, t, req) {
        return Some(r);
    }
    if let Some(r) = bots::handle(ctx, conn, t, req) {
        return Some(r);
    }
    if let Some(r) = crate::shop::handle(ctx, conn, t, req) {
        return Some(r);
    }
    if let Some(r) = crate::social::handle(ctx, conn, t, req) {
        return Some(r);
    }
    if let Some(r) = crate::account::handle(ctx, conn, t, req) {
        return Some(r);
    }
    if let Some(r) = crate::packs::handle(ctx, conn, t, req) {
        return Some(r);
    }
    if let Some(r) = crate::push::handle(ctx, conn, t, req) {
        return Some(r);
    }
    if let Some(r) = crate::notices::handle(ctx, conn, t, req) {
        return Some(r);
    }
    if let Some(r) = crate::share::handle(ctx, conn, t, req) {
        return Some(r);
    }
    if let Some(r) = crate::stories::handle(ctx, conn, t, req) {
        return Some(r);
    }
    if let Some(r) = crate::promo::handle(ctx, conn, t, req) {
        return Some(r);
    }
    Some(match t {
        "voice_join" => ctx.voice_join(conn, get(req, "channelId")),
        "voice_leave" => ctx.voice_leave(conn).map(|_| empty()),
        "voice_update" => ctx.voice_update(conn, req).map(|_| empty()),
        "signal" => ctx.voice_signal(conn, get(req, "to"), get(req, "data")).map(|_| empty()),
        "ping" => Ok(empty()),
        _ => return None,
    })
}
