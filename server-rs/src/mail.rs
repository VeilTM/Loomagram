//! Письма с кодом входа: через Gmail (SMTP) или через скрипт Google. Настройки лежат в mail.json
//! рядом с базой: {"user": "...@gmail.com", "pass": "пароль приложения"} или {"script": "https://script.google.com/.../exec"}.
use crate::app::Ctx;
use lettre::message::Mailbox;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use serde_json::Value;

fn subject(code: &str) -> String {
    format!("{code} — код входа в Loomagram")
}

fn body(code: &str) -> String {
    format!("Ваш код для входа в Loomagram: {code}\n\nОн действует 10 минут. Если вы не входили, просто удалите это письмо.")
}

impl Ctx {
    fn mail_config(&self) -> Option<Value> {
        let text = std::fs::read_to_string(self.data_dir.join("mail.json")).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn mail_configured(&self) -> bool {
        self.mail_config().map_or(false, |c| c.get("script").is_some() || (c.get("user").is_some() && c.get("pass").is_some()))
    }

    pub async fn send_code(&self, email: &str, code: &str) -> Result<(), String> {
        let config = self.mail_config().ok_or("почта не настроена")?;
        deliver(&config, email, code).await
    }
}

/// Отправляет письмо по настройкам из mail.json (используется и сервером, и меню настройки).
pub async fn deliver(config: &Value, email: &str, code: &str) -> Result<(), String> {
    {
        if let Some(url) = config.get("script").and_then(Value::as_str) {
            let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(20)).build().map_err(|e| e.to_string())?;
            let answer = client
                .post(url)
                .body(serde_json::json!({"to": email, "code": code}).to_string())
                .send()
                .await
                .map_err(|e| format!("скрипт Google недоступен: {e}"))?
                .text()
                .await
                .unwrap_or_default();
            return if answer.trim() == "sent" { Ok(()) } else { Err("Скрипт Google не отправил письмо".into()) };
        }
        let user = config.get("user").and_then(Value::as_str).ok_or("почта не настроена")?;
        let pass = config.get("pass").and_then(Value::as_str).ok_or("почта не настроена: нужен пароль приложения (pass)")?;
        let from: Mailbox = format!("Loomagram <{user}>").parse().map_err(|e| format!("{e}"))?;
        let to: Mailbox = email.parse().map_err(|e| format!("{e}"))?;
        let message = Message::builder().from(from).to(to).subject(subject(code)).body(body(code)).map_err(|e| e.to_string())?;
        let transport = AsyncSmtpTransport::<Tokio1Executor>::relay("smtp.gmail.com")
            .map_err(|e| e.to_string())?
            .credentials(Credentials::new(user.to_string(), pass.replace(char::is_whitespace, "")))
            .timeout(Some(std::time::Duration::from_secs(20)))
            .build();
        transport.send(message).await.map(|_| ()).map_err(|e| e.to_string())
    }
}
