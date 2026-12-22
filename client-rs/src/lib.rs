//! Весь клиент: на компьютере его запускает main.rs, на Android — Java-оболочка из android/.
mod api;
mod app;
#[cfg_attr(target_arch = "wasm32", path = "web/call.rs")]
mod call;
#[cfg_attr(target_arch = "wasm32", path = "web/circle.rs")]
mod circle;
mod config;
mod desktop;
mod e2e;
mod invite;
mod net;
mod platform;
mod preview;
mod rt;
mod socket;
mod settings;
mod state;
mod stickers;
mod theme;
mod ui_alerts;
mod ui_call;
mod ui_chat;
mod ui_kit;
mod ui_dialogs;
mod gift_art;
mod ui_extra;
mod ui_feed;
mod ui_login;
mod ui_packs;
mod ui_side;
mod ui_staff;
mod ui_stories;
mod ui_voice;
mod update;
mod vault;
#[cfg_attr(target_arch = "wasm32", path = "web/voice_note.rs")]
mod voice_note;
#[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
mod video;
#[cfg(windows)]
mod video_player;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod selftest;

use app::{App, Screen};
use eframe::egui;
use std::time::Duration;

impl eframe::App for App {
    #[cfg(target_os = "android")]
    fn raw_input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        platform::android::feed_input(input);
        // атлас шрифта уже: на слабых видеочипах дробные координаты в нём точнее
        input.max_texture_side = input.max_texture_side.map(|side| side.min(2048));
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // крестик прячет программу в трей: сообщения и звонки продолжают приходить
        if self.tray.is_some() && ctx.input(|i| i.viewport().close_requested()) && !desktop::QUIT.load(std::sync::atomic::Ordering::Relaxed) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            desktop::hide();
        }
        if std::mem::take(&mut self.start_hidden) {
            desktop::hide();
        }
        theme::follow(ctx, self.settings.theme);
        self.narrow = ctx.screen_rect().width() < 700.0;
        self.poll();
        self.take_picked();
        #[cfg(target_os = "android")]
        if platform::android::take_back() {
            self.back();
        }
        self.focused = !desktop::hidden() && ctx.input(|i| i.viewport().focused.unwrap_or(true));
        self.alerts_tick();
        match self.screen {
            Screen::Setup | Screen::Login => self.show_auth(ctx),
            Screen::Main => {
                #[cfg(target_os = "android")]
                platform::android::ask_permissions_once();
                self.show_main(ctx);
            }
        }
        #[cfg(windows)]
        {
            // ролик, который ушёл с экрана (другой чат, прокрутка), не должен играть
            let pass = ctx.cumulative_pass_nr();
            for video in self.videos.values() {
                if let app::Video::Ready { player, seen, .. } = video {
                    if *seen + 1 < pass && player.state().playing {
                        player.pause();
                    }
                }
            }
        }
        #[cfg(windows)]
        self.show_theater(ctx);
        self.show_invite(ctx);
        self.show_repost(ctx);
        self.show_packs(ctx);
        self.show_devices(ctx);
        self.show_toasts(ctx);
        #[cfg(target_os = "android")]
        platform::android::sync_keyboard(ctx);
        #[cfg(target_os = "android")]
        platform::android::keep_alive(self.call.is_some(), self.call.as_ref().map_or(false, |c| c.camera()));
        ctx.request_repaint_after(Duration::from_secs(1));
    }
}

impl App {
    fn take_picked(&mut self) {
        // пока выбирали файл, телефон мог отключить свёрнутое приложение от сети: ждём, когда вернётся связь
        if !matches!(self.conn, net::Conn::Online) {
            return;
        }
        self.voice_errors();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(path) = platform::take_picked() {
            if let Some(id) = self.picking.take() {
                self.send_file(id, path);
            } else if self.stories.draft.is_some() || self.feed.picking || self.packs.picking {
                match std::fs::read(&path) {
                    Ok(bytes) if self.packs.picking => self.pack_media(bytes),
                    Ok(bytes) => {
                        let name = path.file_name().map_or("file".into(), |n| n.to_string_lossy().to_string());
                        if self.feed.picking {
                            self.page_media(name, bytes);
                        } else {
                            self.story_media(name, bytes, Some(&path));
                        }
                    }
                    Err(_) => self.toast("Не удалось прочитать файл"),
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        if let Some((name, bytes)) = platform::take_picked() {
            if let Some(id) = self.picking.take() {
                self.send_bytes(id, name, bytes);
            } else if self.packs.picking {
                self.pack_media(bytes);
            } else if self.feed.picking {
                self.page_media(name, bytes);
            } else {
                self.story_media(name, bytes, None);
            }
        }
    }

    #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
    fn confirm_paste(&mut self, ctx: &egui::Context, selected: Option<i64>) {
        let Some(png) = self.pasted.clone() else { return };
        let Some(chat) = selected else {
            self.pasted = None;
            return;
        };
        let mut open = true;
        let (mut send, mut cancel) = (false, false);
        ui_dialogs::modal_small(ctx, "Отправить картинку из буфера?", &mut open, |ui| {
            ui.add(egui::Image::from_bytes("bytes://pasted.png", png.clone()).max_width(360.0).max_height(300.0).rounding(theme::ROUND_ROW));
            ui.horizontal(|ui| {
                send = ui_kit::primary_short(ui, "Отправить", true) || ui.input(|i| i.key_pressed(egui::Key::Enter));
                cancel = ui_kit::soft(ui, "Отмена").clicked();
            });
        });
        if send {
            self.pasted = None;
            self.send_bytes(chat, "Картинка из буфера.png".into(), png);
        } else if cancel || !open {
            self.pasted = None;
        }
    }

    /// Кнопка «Назад» на телефоне: сначала закрывает окна, потом чат, потом сворачивает приложение.
    #[cfg(target_os = "android")]
    fn back(&mut self) {
        // меню сообщения и панель стикеров egui закрывает сам по Escape
        if self.ctx.is_context_menu_open() || self.ctx.memory(|m| m.any_popup_open()) {
            platform::android::press_escape();
            return;
        }
        if self.hide_call_screen() {
            return;
        }
        if self.close_overlay() {
            return;
        }
        if self.selected.take().is_none() {
            platform::android::background();
        }
    }

    fn show_main(&mut self, ctx: &egui::Context) {
        let cover = self.feed.commenting() && ctx.screen_rect().width() < 1080.0;
        let selected = self.in_chat().filter(|id| !cover && self.data.channel(*id).is_some());
        let social = self.feed.shown();
        // на телефоне помещается что-то одно: список чатов или переписка
        let list = self.narrow && selected.is_none() && !social && !cover;
        self.call_tick(ctx);
        if self.show_call_screen(ctx) {
            self.show_extra(ctx);
            return;
        }
        if self.show_story(ctx) {
            self.story_dialogs(ctx);
            self.show_staff(ctx);
            return;
        }
        if self.call.is_some() {
            egui::TopBottomPanel::top("call").frame(egui::Frame::none()).show(ctx, |ui| self.show_call_bar(ui));
        }
        let side = egui::Frame::none().fill(theme::c().side).inner_margin(egui::Margin { left: 8.0, right: 8.0, top: 12.0, bottom: 0.0 });
        if !self.narrow {
            egui::SidePanel::left("side").exact_width(336.0).resizable(false).frame(side).show(ctx, |ui| self.show_side(ui));
        }
        if let Some(info) = self.update.clone() {
            egui::TopBottomPanel::top("update").frame(egui::Frame::none().fill(theme::c().raised).inner_margin(egui::Margin::symmetric(16.0, 8.0))).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(format!("Вышла версия {}", info.version)).family(theme::bold()));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let label = if self.updating { "Устанавливаем…" } else if cfg!(windows) && info.installer.is_some() { "Обновить" } else { "Скачать" };
                        if ui_kit::primary_short(ui, label, !self.updating) {
                            self.install_update();
                        }
                    });
                });
            });
        }
        // рядом с перепиской или лентой комментарии стоят колонкой, если хватает места; иначе занимают их место
        if self.feed.commenting() && !cover {
            egui::SidePanel::right("comments").exact_width(344.0).resizable(false).frame(egui::Frame::none().fill(theme::c().side)).show(ctx, |ui| self.show_comments(ui));
        }
        if let Some(id) = selected {
            egui::TopBottomPanel::bottom("composer")
                .frame(egui::Frame::none().fill(theme::c().main).inner_margin(egui::Margin::symmetric(if self.narrow { 8.0 } else { 16.0 }, 0.0)))
                .show(ctx, |ui| self.show_composer(ui, id));
            egui::TopBottomPanel::top("header")
                .frame(egui::Frame::none().fill(theme::c().main).inner_margin(egui::Margin::symmetric(if self.narrow { 8.0 } else { 12.0 }, 10.0)))
                .show(ctx, |ui| self.show_chat_header(ui, id));
        }
        if cover {
            egui::CentralPanel::default().frame(egui::Frame::none().fill(theme::c().side)).show(ctx, |ui| self.show_comments(ui));
        } else if social {
            egui::CentralPanel::default().frame(egui::Frame::none().fill(theme::c().main)).show(ctx, |ui| self.show_social(ui));
        } else if list {
            egui::CentralPanel::default().frame(side).show(ctx, |ui| self.show_side(ui));
        } else {
            egui::CentralPanel::default().frame(egui::Frame::none().fill(theme::c().main).inner_margin(egui::Margin::symmetric(if self.narrow { 8.0 } else { 16.0 }, 0.0))).show(ctx, |ui| match selected {
                Some(id) => {
                    ui_kit::wallpaper(ui, ui.max_rect().expand2(egui::vec2(16.0, 0.0)), self.settings.wall);
                    self.show_feed(ui, id);
                }
                None => {
                    ui.vertical_centered(|ui| {
                        ui.add_space(ui.available_height() * 0.42);
                        ui.label(egui::RichText::new(if self.ready { "Выберите чат" } else { "Подключаемся к серверу…" }).color(theme::c().muted));
                    });
                }
            });
        }
        if let Some(id) = selected {
            self.mark_read(id);
        }
        for file in ctx.input(|i| i.raw.dropped_files.clone()) {
            if let (Some(id), Some(path)) = (selected, file.path) {
                self.send_file(id, path);
            }
        }
        #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
        {
            // при Ctrl+V с картинкой egui не присылает ничего на нажатие, но отпускание клавиши V приходит
            let pasted = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::V, pressed: false, modifiers, .. } if modifiers.command)));
            if pasted && selected.is_some() && self.pasted.is_none() {
                self.pasted = platform::clipboard_image();
                if self.pasted.is_some() {
                    ctx.forget_image("bytes://pasted.png");
                }
            }
            self.confirm_paste(ctx, selected);
        }
        if selected.is_some() && ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            let screen = ctx.screen_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drop-here")));
            painter.rect_filled(screen, 0.0, theme::c().canvas.gamma_multiply(0.85));
            painter.text(screen.center(), egui::Align2::CENTER_CENTER, "Отпустите, чтобы отправить в этот чат", egui::FontId::proportional(16.0), theme::c().text);
        }
        self.show_drawer(ctx);
        self.shortcuts(ctx);
        self.show_extra(ctx);
        self.show_dialogs(ctx);
        self.story_dialogs(ctx);
        self.show_staff(ctx);
    }

    fn mark_read(&mut self, id: i64) {
        use state::int;
        let Some(channel) = self.data.channel(id) else { return };
        let last = int(channel, "lastMessageId");
        if self.focused && int(channel, "unread") > 0 && last > 0 {
            self.quiet("read", serde_json::json!({ "channelId": id, "messageId": last }));
            let _ = self.data.push(&serde_json::json!({ "t": "read", "channelId": id, "messageId": last }), None);
        }
    }

    fn show_toasts(&mut self, ctx: &egui::Context) {
        if self.toasts.is_empty() {
            return;
        }
        egui::Area::new(egui::Id::new("toasts")).anchor(egui::Align2::CENTER_BOTTOM, [0.0, -70.0]).order(egui::Order::Foreground).show(ctx, |ui| {
            for (text, at) in &self.toasts {
                ui.set_opacity(ui_kit::appear(ui.ctx(), ("toast", *at)));
                egui::Frame::none().fill(theme::c().raised).stroke(egui::Stroke::new(1.0_f32, theme::c().line_strong)).rounding(theme::ROUND_ROW).shadow(theme::shadow()).inner_margin(egui::Margin::symmetric(12.0, 8.0)).show(ui, |ui| {
                    ui.label(text);
                });
                ui.add_space(4.0);
            }
        });
    }
}

#[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
pub fn run() -> eframe::Result {
    if !desktop::single_instance() {
        return Ok(());
    }
    let icon = image::load_from_memory(include_bytes!("../../src/main/icon.png")).ok().map(|img| {
        let rgba = img.to_rgba8();
        egui::IconData { width: rgba.width(), height: rgba.height(), rgba: rgba.into_raw() }
    });
    let mut viewport = egui::ViewportBuilder::default().with_inner_size([1200.0, 780.0]).with_min_inner_size([800.0, 560.0]).with_title("Loomagram");
    if let Some(icon) = icon {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    eframe::run_native("Loomagram", eframe::NativeOptions { viewport, ..Default::default() }, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}

#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(activity: winit::platform::android::activity::AndroidApp) {
    use winit::platform::android::EventLoopBuilderExtAndroid;
    if let Some(dir) = activity.internal_data_path() {
        config::set_dir(dir);
    }
    platform::android::init(&activity);
    let options = eframe::NativeOptions {
        event_loop_builder: Some(Box::new(move |builder| {
            builder.with_android_app(activity);
        })),
        ..Default::default()
    };
    let _ = eframe::run_native(
        "Loomagram",
        options,
        Box::new(|cc| {
            platform::android::attach(&cc.egui_ctx);
            Ok(Box::new(App::new(cc)))
        }),
    );
    // eframe не умеет открыться во второй раз в том же процессе
    std::process::exit(0);
}

/// Вход веб-версии: спрашиваем у сервера ключ и код доступа и рисуем программу на всю страницу.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub async fn web_main() -> Result<(), wasm_bindgen::JsValue> {
    use wasm_bindgen::JsCast;
    let window = web_sys::window().ok_or("нет окна")?;
    let origin = window.location().origin()?;
    let invite = async {
        let value: serde_json::Value = reqwest::get(format!("{origin}/web.json")).await.ok()?.json().await.ok()?;
        Some(format!("vgw.{}.{}", value["publicKey"].as_str()?, value["accessToken"].as_str()?))
    }
    .await;
    config::set_web(origin, invite);
    let canvas = window.document().and_then(|d| d.get_element_by_id("app")).ok_or("нет холста")?.dyn_into::<web_sys::HtmlCanvasElement>()?;
    eframe::WebRunner::new().start(canvas, eframe::WebOptions::default(), Box::new(|cc| Ok(Box::new(App::new(cc))))).await
}
