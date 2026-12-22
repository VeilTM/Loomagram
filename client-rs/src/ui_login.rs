//! Экраны до входа: адрес сервера (если не вшит), почта, код из письма, имя нового аккаунта.
use crate::{
    app::{App, Screen, Step},
    invite, theme,
    ui_kit::{caption, error_box, field, primary, text_link},
};
use eframe::egui::{self, Align, Key, Layout, RichText};

fn enter_pressed(ui: &egui::Ui, response: &egui::Response) -> bool {
    response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
}

impl App {
    pub fn show_auth(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().frame(egui::Frame::none().fill(theme::c().canvas)).show(ctx, |ui| {
            ui.with_layout(Layout::top_down(Align::Center), |ui| {
                ui.add_space((ui.available_height() * 0.5 - 240.0).max(16.0));
                let narrow = ui.ctx().screen_rect().width() < 500.0;
                egui::Frame::none()
                    .fill(theme::c().side)
                    .stroke(egui::Stroke::new(1.0_f32, theme::c().line))
                    .rounding(theme::ROUND_WINDOW)
                    .inner_margin(egui::Margin::same(if narrow { 20.0 } else { 32.0 }))
                    .show(ui, |ui| {
                        ui.set_width(336f32.min(ui.ctx().screen_rect().width() - 72.0));
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.horizontal(|ui| {
                            ui.add(egui::Image::new(egui::include_image!("../../src/main/icon.png")).fit_to_exact_size(egui::vec2(32.0, 32.0)).rounding(theme::ROUND));
                            ui.label(RichText::new("Loomagram").size(16.0).family(theme::bold()));
                        });
                        ui.add_space(20.0);
                        match self.screen {
                            Screen::Setup => self.setup_form(ui),
                            _ => self.login_form(ui),
                        }
                        if !self.forms.error.is_empty() {
                            ui.add_space(12.0);
                            error_box(ui, &self.forms.error);
                        }
                        });
                    });
                ui.add_space(16.0);
                ui.label(RichText::new("Личные переписки зашифрованы").size(12.0).color(theme::c().muted));
            });
        });
    }

    fn setup_form(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Подключение к серверу").size(20.0).family(theme::bold()));
        ui.label(RichText::new("Адрес и приглашение вам пришлёт тот, кто его настроил.").color(theme::c().muted));
        ui.add_space(8.0);
        caption(ui, "Адрес сервера");
        field(ui, &mut self.forms.url, "https://loomagram.site");
        ui.add_space(4.0);
        caption(ui, "Приглашение");
        field(ui, &mut self.forms.invite, "vg1.…");
        ui.add_space(12.0);
        let ready = !self.forms.url.trim().is_empty() && !self.forms.invite.trim().is_empty();
        if primary(ui, "Продолжить", ready) {
            match invite::parse(&self.forms.invite) {
                Ok(_) => {
                    self.forms.error.clear();
                    self.screen = Screen::Login;
                }
                Err(error) => self.forms.error = error,
            }
        }
    }

    fn login_form(&mut self, ui: &mut egui::Ui) {
        let busy = self.forms.busy;
        match self.step {
            Step::Email => {
                ui.label(RichText::new("Войдите по почте").size(20.0).family(theme::bold()));
                ui.add(egui::Label::new(RichText::new("Пришлём шестизначный код. Аккаунт создаётся при первом входе.").color(theme::c().muted)).wrap());
                ui.add_space(12.0);
                caption(ui, "Почта");
                let input = field(ui, &mut self.forms.email, "name@example.com");
                ui.add_space(12.0);
                let ready = self.forms.email.contains('@') && !busy;
                if primary(ui, if busy { "Отправляем…" } else { "Получить код" }, ready) || (ready && enter_pressed(ui, &input)) {
                    self.ask_code();
                }
                if self.build.invite.is_none() {
                    if text_link(ui, "Другой сервер") {
                        self.screen = Screen::Setup;
                    }
                }
            }
            Step::Code | Step::Name => {
                ui.label(RichText::new("Введите код").size(20.0).family(theme::bold()));
                ui.add(egui::Label::new(RichText::new(format!("Мы отправили его на {}", self.forms.email.trim())).color(theme::c().muted)).wrap());
                ui.add_space(12.0);
                caption(ui, "Код из письма");
                let input = field(ui, &mut self.forms.code, "123456");
                let mut submit = enter_pressed(ui, &input);
                if self.step == Step::Name {
                    ui.add_space(4.0);
                    caption(ui, "Как вас зовут (3–24 символа)");
                    let name = field(ui, &mut self.forms.username, "например, anna");
                    submit |= enter_pressed(ui, &name);
                }
                ui.add_space(12.0);
                let ready = self.forms.code.trim().len() >= 6 && !busy && (self.step == Step::Code || self.forms.username.trim().len() >= 3);
                if primary(ui, if busy { "Входим…" } else { "Войти" }, ready) || (ready && submit) {
                    self.do_login();
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let width = ui.available_width();
                    ui.allocate_ui_with_layout(egui::vec2(width * 0.5 - 4.0, 24.0), Layout::left_to_right(Align::Center), |ui| {
                        if text_link(ui, "Другая почта") {
                            self.step = Step::Email;
                            self.forms.code.clear();
                            self.forms.error.clear();
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if text_link(ui, "Отправить ещё раз") && !busy {
                            self.ask_code();
                            self.step = Step::Code;
                        }
                    });
                });
            }
        }
    }
}
