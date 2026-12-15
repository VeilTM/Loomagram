#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]
mod api;
mod app;
mod config;
mod e2e;
mod invite;
mod net;
mod state;
mod theme;
mod ui_chat;
mod ui_kit;
mod ui_dialogs;
mod ui_login;
mod ui_side;
mod vault;
#[cfg(test)]
mod selftest;

use app::{App, Screen};
use eframe::egui;
use std::time::Duration;

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        self.focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        match self.screen {
            Screen::Setup | Screen::Login => self.show_auth(ctx),
            Screen::Main => self.show_main(ctx),
        }
        self.show_toasts(ctx);
        ctx.request_repaint_after(Duration::from_secs(1));
    }
}

impl App {
    fn show_main(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("side")
            .exact_width(344.0)
            .resizable(false)
            .frame(egui::Frame::none().fill(theme::SIDE).inner_margin(egui::Margin { left: 12.0, right: 12.0, top: 14.0, bottom: 8.0 }))
            .show(ctx, |ui| self.show_side(ui));
        let selected = self.selected.filter(|id| self.data.channel(*id).is_some());
        if let Some(id) = selected {
            egui::TopBottomPanel::bottom("composer")
                .frame(egui::Frame::none().fill(theme::MAIN).inner_margin(egui::Margin::symmetric(18.0, 0.0)))
                .show(ctx, |ui| self.show_composer(ui, id));
            egui::TopBottomPanel::top("header")
                .frame(egui::Frame::none().fill(theme::MAIN).stroke(egui::Stroke::new(1.0, theme::LINE)).inner_margin(egui::Margin::symmetric(14.0, 11.0)))
                .show(ctx, |ui| self.show_chat_header(ui, id));
        }
        egui::CentralPanel::default().frame(egui::Frame::none().fill(theme::MAIN).inner_margin(egui::Margin::symmetric(18.0, 0.0))).show(ctx, |ui| match selected {
            Some(id) => self.show_feed(ui, id),
            None => {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() * 0.42);
                    ui.label(egui::RichText::new(if self.ready { "Выберите чат слева" } else { "Подключаемся к серверу…" }).size(18.0).color(theme::MUTED));
                });
            }
        });
        if let Some(id) = selected {
            self.mark_read(id);
        }
        for file in ctx.input(|i| i.raw.dropped_files.clone()) {
            if let (Some(id), Some(path)) = (selected, file.path) {
                self.send_file(id, path);
            }
        }
        self.show_dialogs(ctx);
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
            for (text, _) in &self.toasts {
                egui::Frame::none().fill(theme::RAISED).stroke(egui::Stroke::new(1.0, theme::LINE)).rounding(10.0).inner_margin(egui::Margin::symmetric(14.0, 8.0)).show(ui, |ui| {
                    ui.label(text);
                });
                ui.add_space(4.0);
            }
        });
    }
}

fn main() -> eframe::Result {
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
