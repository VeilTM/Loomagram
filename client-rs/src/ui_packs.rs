//! Свои наборы стикеров. В сообщении такой стикер — буква f и номер файла картинки.
use crate::{
    app::{App, Pend},
    net::Cmd,
    state::{flag, int, text},
    theme,
    ui_dialogs::modal_small,
    ui_kit::{self, Icon, Look},
};
use eframe::egui::{self, vec2, RichText, Sense};
use serde_json::{json, Value};

const MAX_ITEMS: usize = 30;
const MAX_BYTES: usize = 512 * 1024;

struct Item {
    bytes: Vec<u8>,
    uri: String,
}

/// Новый набор или добавка к своему.
#[derive(Default)]
struct Draft {
    /// Номер набора, если стикеры добавляются в него; 0 — новый.
    pack: i64,
    had: usize,
    title: String,
    items: Vec<Item>,
    /// Номера уже загруженных картинок; пусто, пока не нажали «Создать».
    sent: Option<Vec<Value>>,
}

#[derive(Default)]
pub struct Packs {
    list: Vec<Value>,
    asked: bool,
    open: Option<Value>,
    draft: Option<Draft>,
    pub picking: bool,
    sure: bool,
}

impl Packs {
    /// Закрывает верхнее окно. -> было ли что закрывать.
    #[cfg(target_os = "android")]
    pub fn close(&mut self) -> bool {
        self.sure = false;
        self.draft.take().is_some() || self.open.take().is_some()
    }
}

/// Номер файла из имени стикера.
fn file_of(name: &str) -> Option<&str> {
    name.strip_prefix('f').filter(|id| id.len() == 32 && id.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')))
}

/// Вписывает картинку в 512 точек и сохраняет прозрачность. Слишком тяжёлую уменьшает ещё.
fn shrink(bytes: &[u8]) -> Option<Vec<u8>> {
    let picture = image::load_from_memory(bytes).ok()?;
    [512, 384, 256, 160].into_iter().find_map(|side| {
        let small = if picture.width().max(picture.height()) > side { picture.resize(side, side, image::imageops::FilterType::Triangle) } else { picture.clone() };
        let mut out = std::io::Cursor::new(Vec::new());
        small.to_rgba8().write_to(&mut out, image::ImageFormat::Png).ok()?;
        Some(out.into_inner()).filter(|b| b.len() <= MAX_BYTES)
    })
}

/// Длинный список внутри окна прокручивается, короткий окно не растягивает.
fn scroll(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let most = (ui.ctx().screen_rect().height() - 330.0).clamp(160.0, 420.0);
    egui::ScrollArea::vertical().max_height(most).min_scrolled_height(most).show(ui, add);
}

impl App {
    /// Картинка стикера в квадрате со стороной `side`.
    fn own_sticker(&mut self, ui: &mut egui::Ui, file: &str, side: f32) -> egui::Response {
        let (rect, response) = ui.allocate_exact_size(vec2(side, side), Sense::click());
        if response.hovered() {
            ui.painter().rect_filled(rect, theme::ROUND_ROW, theme::c().hover);
        }
        match self.image(&json!({ "id": file, "name": "sticker.png", "mime": "image/png" })) {
            Some(uri) => egui::Image::new(uri).fit_to_exact_size(rect.size()).paint_at(ui, rect.shrink(2.0)),
            None if matches!(self.images.get(file), Some(crate::app::Img::Failed)) => {
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "Стикер\nудалён", egui::FontId::proportional(12.0), theme::c().muted);
            }
            None => {}
        }
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    }

    /// Стикер в сообщении: свой открывает набор по нажатию.
    pub fn show_sticker(&mut self, ui: &mut egui::Ui, name: &str) {
        let Some(file) = file_of(name) else {
            crate::stickers::show(ui, name);
            return;
        };
        if self.own_sticker(ui, file, 128.0).on_hover_text("Открыть набор").clicked() {
            self.request("pack_of", json!({ "sticker": name }), Pend::PackOpen);
        }
    }

    /// Наборы под встроенными стикерами. -> имя выбранного.
    pub fn pick_own_sticker(&mut self, ui: &mut egui::Ui) -> Option<String> {
        if !self.packs.asked {
            self.packs.asked = true;
            self.request("packs", json!({}), Pend::Packs);
        }
        let mut chosen = None;
        let list = std::mem::take(&mut self.packs.list);
        for pack in &list {
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(RichText::new(text(pack, "title")).size(13.0).family(theme::bold()));
                if ui_kit::icon_button(ui, Icon::More, 28.0, Look::Ghost).on_hover_text("Набор").clicked() {
                    self.packs.open = Some(pack.clone());
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                for file in pack["items"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                    if self.own_sticker(ui, file, 56.0).clicked() {
                        chosen = Some(format!("f{file}"));
                    }
                }
            });
        }
        self.packs.list = list;
        ui.separator();
        if ui_kit::soft(ui, "Создать свой набор").clicked() {
            self.packs.draft = Some(Draft::default());
        }
        chosen
    }

    pub fn show_packs(&mut self, ctx: &egui::Context) {
        self.show_pack(ctx);
        self.show_pack_draft(ctx);
    }

    fn show_pack(&mut self, ctx: &egui::Context) {
        let Some(pack) = self.packs.open.clone() else { return };
        let (id, mine, added) = (int(&pack, "id"), int(&pack, "ownerId") == self.data.me_id(), flag(&pack, "added"));
        let items: Vec<String> = pack["items"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(String::from)).collect();
        let mut open = true;
        let mut act = 0;
        modal_small(ctx, text(&pack, "title"), &mut open, |ui| {
            let author = if mine { "Ваш набор".to_string() } else { format!("Автор: {}", self.data.user_name(int(&pack, "ownerId"))) };
            ui.label(RichText::new(author).size(13.0).color(theme::c().muted));
            scroll(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for file in &items {
                        self.own_sticker(ui, file, 80.0);
                    }
                });
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if !mine {
                    let go = if added { ui_kit::soft(ui, "Убрать у себя").clicked() } else { ui_kit::primary_short(ui, "Добавить себе", true) };
                    act = go as i32;
                    return;
                }
                if items.len() < MAX_ITEMS && ui_kit::soft(ui, "Добавить стикеры").clicked() {
                    act = 2;
                }
                let label = if self.packs.sure { "Точно удалить у всех?" } else { "Удалить набор" };
                if ui.add(egui::Button::new(RichText::new(label).color(theme::c().danger))).clicked() {
                    act = if self.packs.sure { 3 } else { 4 };
                }
            });
        });
        match act {
            1 => self.request("pack_follow", json!({ "id": id, "value": !added }), Pend::PackSaved),
            2 => self.packs.draft = Some(Draft { pack: id, had: items.len(), title: text(&pack, "title").into(), ..Draft::default() }),
            3 => {
                self.packs.list.retain(|p| int(p, "id") != id);
                self.quiet("pack_delete", json!({ "id": id }));
            }
            4 => self.packs.sure = true,
            _ => {}
        }
        if !open || matches!(act, 1..=3) {
            (self.packs.open, self.packs.sure) = (None, false);
        }
    }

    fn show_pack_draft(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.packs.draft.take() else { return };
        let (mut open, mut pick, mut save, mut away) = (true, false, false, None);
        let busy = draft.sent.is_some();
        modal_small(ctx, if draft.pack > 0 { "Добавить стикеры" } else { "Новый набор стикеров" }, &mut open, |ui| {
            if draft.pack == 0 {
                ui_kit::caption(ui, "Название");
                ui.add_enabled_ui(!busy, |ui| ui_kit::field(ui, &mut draft.title, "Например, Мой кот"));
            }
            ui.label(RichText::new("До 30 картинок. Лучше всего PNG или WebP с прозрачным фоном. Нажмите на стикер, чтобы убрать.").size(13.0).color(theme::c().muted));
            scroll(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (i, item) in draft.items.iter().enumerate() {
                        let picture = egui::Image::new(item.uri.clone()).fit_to_exact_size(vec2(72.0, 72.0));
                        if ui.add(egui::ImageButton::new(picture).frame(false)).on_hover_text("Убрать").clicked() && !busy {
                            away = Some(i);
                        }
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.add_enabled_ui(!busy && draft.had + draft.items.len() < MAX_ITEMS, |ui| pick = ui_kit::soft(ui, "Выбрать картинку").clicked());
                let ready = !busy && !draft.items.is_empty() && (draft.pack > 0 || !draft.title.trim().is_empty());
                let label = match &draft.sent {
                    Some(sent) => format!("Загружаем {} из {}", sent.len() + 1, draft.items.len()),
                    None if draft.pack > 0 => "Добавить".into(),
                    None => "Создать набор".into(),
                };
                save = ui_kit::primary_short(ui, &label, ready);
            });
        });
        if let Some(i) = away {
            draft.items.remove(i);
        }
        if save {
            draft.sent = Some(vec![]);
        }
        if open {
            self.packs.draft = Some(draft);
        } else {
            self.packs.picking = false;
        }
        if pick {
            (self.picking, self.packs.picking) = (None, true);
            crate::platform::pick_file();
        }
        if save {
            self.upload_sticker();
        }
    }

    /// Картинка, выбранная для набора.
    pub fn pack_media(&mut self, bytes: Vec<u8>) {
        self.packs.picking = false;
        let Some(bytes) = shrink(&bytes) else {
            self.toast("Эта картинка не открывается, выберите другую");
            return;
        };
        let uri = format!("bytes://sticker-draft-{}.png", self.next_tag());
        self.ctx.include_bytes(uri.clone(), bytes.clone());
        if let Some(draft) = &mut self.packs.draft {
            draft.items.push(Item { bytes, uri });
        }
    }

    /// Картинки уходят по одной; после последней сохраняется сам набор.
    fn upload_sticker(&mut self) {
        let Some(draft) = &self.packs.draft else { return };
        let Some(sent) = &draft.sent else { return };
        match draft.items.get(sent.len()) {
            Some(item) => {
                let bytes = item.bytes.clone();
                let tag = self.next_tag();
                self.pend.insert(tag, Pend::StickerFile);
                if let Some(cmd) = &self.cmd {
                    let _ = cmd.send(Cmd::UploadPlain { tag, name: "sticker.png".into(), mime: "image/png".into(), bytes });
                }
            }
            None if draft.pack > 0 => self.request("pack_add", json!({ "id": draft.pack, "files": sent }), Pend::PackSaved),
            None => self.request("pack_create", json!({ "title": draft.title.trim(), "files": sent }), Pend::PackSaved),
        }
    }

    pub fn packs_reply(&mut self, pend: Pend, ok: Value) {
        match pend {
            Pend::Packs => self.packs.list = ok["packs"].as_array().cloned().unwrap_or_default(),
            Pend::PackOpen => self.packs.open = Some(ok["pack"].clone()),
            Pend::StickerFile => {
                let id = if ok["file"]["id"].is_string() { ok["file"]["id"].clone() } else { ok["id"].clone() };
                if let Some(sent) = self.packs.draft.as_mut().and_then(|d| d.sent.as_mut()) {
                    sent.push(id);
                    self.upload_sticker();
                }
            }
            Pend::PackSaved => {
                let pack = ok["pack"].clone();
                let added = flag(&pack, "added");
                self.packs.list.retain(|p| int(p, "id") != int(&pack, "id"));
                if added {
                    self.packs.list.insert(0, pack);
                }
                if self.packs.draft.as_ref().map_or(false, |d| d.sent.is_some()) {
                    self.packs.draft = None;
                }
                self.toast(if added { "Набор в ваших стикерах" } else { "Набор убран" });
            }
            _ => {}
        }
    }

    pub fn packs_failed(&mut self, error: String) {
        if let Some(draft) = &mut self.packs.draft {
            draft.sent = None;
        }
        self.toast(error);
    }
}

/* ---------- устройства и удаление аккаунта ---------- */

#[derive(Default)]
pub struct Devices {
    list: Option<Vec<Value>>,
    /// Юзернейм, который набирают, чтобы удалить аккаунт.
    erase: Option<String>,
}

impl Devices {
    #[cfg(target_os = "android")]
    pub fn close(&mut self) -> bool {
        self.erase.take().is_some() || self.list.take().is_some()
    }
}

/// Как эта программа называется в списке устройств.
pub fn device() -> &'static str {
    if cfg!(target_os = "android") {
        "Приложение, Android"
    } else if cfg!(windows) {
        "Программа, Windows"
    } else if cfg!(target_arch = "wasm32") {
        "Браузер"
    } else {
        "Программа, Linux"
    }
}

impl App {
    pub fn open_devices(&mut self) {
        self.request("sessions", json!({}), Pend::Devices);
    }

    pub fn open_erase(&mut self) {
        self.devices.erase = Some(String::new());
    }

    pub fn devices_reply(&mut self, pend: Pend, ok: Value) {
        match pend {
            Pend::Devices => self.devices.list = ok["items"].as_array().cloned(),
            Pend::DeviceOut => {
                self.toast("Готово: там аккаунт закрыт");
                self.open_devices();
            }
            Pend::Erased => self.logout("Аккаунт удалён"),
            _ => {}
        }
    }

    pub fn show_devices(&mut self, ctx: &egui::Context) {
        if let Some(list) = self.devices.list.clone() {
            let (mut open, mut out) = (true, None);
            modal_small(ctx, "Мои устройства", &mut open, |ui| {
                scroll(ui, |ui| for one in &list {
                    let current = flag(one, "current");
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            let name = Some(text(one, "device")).filter(|d| !d.is_empty()).unwrap_or("Неизвестное устройство");
                            ui.label(RichText::new(name).family(theme::bold()));
                            let seen = one["seenAt"].as_i64().unwrap_or(int(one, "createdAt"));
                            let line = if current { "Это устройство".to_string() } else { format!("Был вход {}", crate::ui_side::fmt_time(seen)) };
                            ui.label(RichText::new(line).size(13.0).color(theme::c().muted));
                        });
                        if !current {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui_kit::soft(ui, "Выйти").clicked() {
                                    out = Some(json!({ "id": one["id"] }));
                                }
                            });
                        }
                    });
                    ui.separator();
                });
                if list.len() > 1 && ui.add(egui::Button::new(RichText::new("Выйти на всех остальных").color(theme::c().danger))).clicked() {
                    out = Some(json!({ "others": true }));
                }
            });
            if let Some(what) = out {
                self.request("session_drop", what, Pend::DeviceOut);
            }
            if !open {
                self.devices.list = None;
            }
        }
        if let Some(mut typed) = self.devices.erase.clone() {
            let name = text(&self.data.me, "username").to_string();
            let (mut open, mut go) = (true, false);
            modal_small(ctx, "Удалить аккаунт", &mut open, |ui| {
                ui.add(egui::Label::new("Исчезнут профиль, страница, ваши сообщения, подарки и личные чаты, в том числе у собеседников. Вернуть ничего нельзя.").wrap());
                ui_kit::caption(ui, &format!("Чтобы подтвердить, введите свой юзернейм: {name}"));
                ui_kit::field(ui, &mut typed, &name);
                let same = typed.trim().trim_start_matches('@').to_lowercase() == name.to_lowercase();
                ui.add_space(4.0);
                go = ui.add_enabled(same, egui::Button::new(RichText::new("Удалить навсегда").color(theme::c().danger))).clicked();
            });
            if go {
                self.request("delete_me", json!({ "username": typed.trim() }), Pend::Erased);
            }
            self.devices.erase = Some(typed).filter(|_| open && !go);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stickers_fit_the_server_limits() {
        assert_eq!(file_of("f0123456789abcdef0123456789abcdef"), Some("0123456789abcdef0123456789abcdef"));
        assert!(file_of("fun").is_none() && file_of("hello").is_none());
        // шумная картинка сжимается хуже всего
        let noisy = image::RgbaImage::from_fn(900, 600, |x, y| image::Rgba([(x * 7 + y * 13) as u8, (x * x + y) as u8, (y * y + x * 3) as u8, (x + y) as u8]));
        let mut png = std::io::Cursor::new(Vec::new());
        noisy.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let small = shrink(&png.into_inner()).unwrap();
        let back = image::load_from_memory(&small).unwrap();
        assert!(small.len() <= MAX_BYTES && back.width() <= 512 && back.color().has_alpha());
        assert!(shrink(b"not a picture").is_none());
    }
}
