//! Экраны до входа: адрес сервера (если не вшит), почта, код из письма, имя нового аккаунта.
use crate::{
    app::{App, Screen, Step},
    invite, theme,
    ui_kit::{self, caption, error_box, field, primary, text_link},
};
use eframe::egui::{self, Align, Key, Layout, RichText, Rounding};

fn enter_pressed(ui: &egui::Ui, response: &egui::Response) -> bool {
    response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
}

impl App {
    pub fn show_auth(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().frame(egui::Frame::none().fill(theme::CANVAS)).show(ctx, |ui| {
            ui.with_layout(Layout::top_down(Align::Center), |ui| {
                ui.add_space((ui.available_height() * 0.5 - 250.0).max(16.0));
                egui::Frame::none()
                    .fill(theme::SIDE)
                    .stroke(egui::Stroke::new(1.0, theme::LINE))
                    .rounding(Rounding::same(24.0))
                    .inner_margin(egui::Margin::symmetric(if ui.ctx().screen_rect().width() < 500.0 { 20.0 } else { 36.0 }, 34.0))
                    .shadow(egui::epaint::Shadow { offset: egui::vec2(0.0, 18.0), blur: 60.0, spread: 0.0, color: egui::Color32::from_black_alpha(150) })
                    .show(ui, |ui| {
                        ui.set_width(360f32.min(ui.ctx().screen_rect().width() - 72.0));
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.vertical_centered(|ui| {
                            ui.add(egui::Image::new(egui::include_image!("../../src/main/icon.png")).fit_to_exact_size(egui::vec2(68.0, 68.0)).rounding(Rounding::same(18.0)));
                            ui.add_space(12.0);
                            ui.label(RichText::new("Loomagram").size(32.0).family(theme::display()));
                        });
                        ui.add_space(18.0);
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
                ui.add_space(14.0);
                ui.label(RichText::new("Личные переписки зашифрованы").size(12.5).color(theme::MUTED));
            });
        });
    }

    fn setup_form(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Подключитесь к серверу. Адрес и приглашение вам пришлёт тот, кто его настроил.").size(14.5).color(theme::SOFT));
        ui.add_space(10.0);
        caption(ui, "Адрес сервера");
        field(ui, &mut self.forms.url, "https://loomagram.site");
        ui.add_space(4.0);
        caption(ui, "Приглашение");
        field(ui, &mut self.forms.invite, "vg1.…");
        ui.add_space(14.0);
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
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("Войдите по почте").size(17.0).family(theme::bold()));
                    ui.add_space(2.0);
                    ui.add(egui::Label::new(RichText::new("Пришлём шестизначный код. Аккаунт создаётся при первом входе.").size(13.5).color(theme::MUTED)).wrap());
                });
                ui.add_space(14.0);
                caption(ui, "Почта");
                let input = field(ui, &mut self.forms.email, "name@example.com");
                ui.add_space(14.0);
                let ready = self.forms.email.contains('@') && !busy;
                if primary(ui, if busy { "Отправляем…" } else { "Получить код" }, ready) || (ready && enter_pressed(ui, &input)) {
                    self.ask_code();
                }
                if self.build.invite.is_none() {
                    ui.vertical_centered(|ui| {
                        if text_link(ui, "Другой сервер") {
                            self.screen = Screen::Setup;
                        }
                    });
                }
            }
            Step::Code | Step::Name => {
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("Введите код").size(17.0).family(theme::bold()));
                    ui.add_space(2.0);
                    ui.add(egui::Label::new(RichText::new(format!("Мы отправили его на {}", self.forms.email.trim())).size(13.5).color(theme::MUTED)).wrap());
                });
                ui.add_space(14.0);
                caption(ui, "Код из письма");
                let input = field(ui, &mut self.forms.code, "123456");
                let mut submit = enter_pressed(ui, &input);
                if self.step == Step::Name {
                    ui.add_space(4.0);
                    caption(ui, "Как вас зовут (3–24 символа)");
                    let name = field(ui, &mut self.forms.username, "например, anna");
                    submit |= enter_pressed(ui, &name);
                }
                ui.add_space(14.0);
                let ready = self.forms.code.trim().len() >= 6 && !busy && (self.step == Step::Code || self.forms.username.trim().len() >= 3);
                if primary(ui, if busy { "Входим…" } else { "Войти" }, ready) || (ready && submit) {
                    self.do_login();
                }
                ui.add_space(2.0);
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
