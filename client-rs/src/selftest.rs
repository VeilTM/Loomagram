//! Проверка на живом сервере. Запускается, только если заданы LOOMAGRAM_TEST_URL, LOOMAGRAM_TEST_INVITE и
//! LOOMAGRAM_TEST_CODES (папка, куда тестовая «почта» кладёт коды).
use crate::{
    api, invite,
    net::{self, Cmd, Event, Link, Sink},
};
use serde_json::{json, Value};
use std::{
    sync::{mpsc::{channel, Receiver}, Arc},
    time::{Duration, Instant},
};
use tokio::sync::mpsc::UnboundedSender;

struct Client {
    cmd: UnboundedSender<Cmd>,
    rx: Receiver<Event>,
    pushes: Vec<Value>,
    tag: u64,
    me: i64,
}

impl Client {
    fn connect(rt: &tokio::runtime::Runtime, url: &str, token: &str, public_key: &str) -> Client {
        let (tx, rx) = channel();
        let _ = rt;
        // свой исполнитель на каждое соединение; живёт до конца проверки
        let cmd = net::spawn(Box::leak(Box::new(crate::rt::Rt::new())), Link { url: url.into(), token: token.into(), public_key: public_key.into() }, Sink { tx, repaint: Arc::new(|| {}) });
        let mut client = Client { cmd, rx, pushes: vec![], tag: 0, me: 0 };
        let ready = client.until(|e| matches!(e, Event::Ready(_)), 15);
        let Event::Ready(msg) = ready else { unreachable!() };
        client.me = msg["me"]["id"].as_i64().unwrap();
        client
    }

    /// Ждёт событие, остальные откладывает.
    fn until(&mut self, want: impl Fn(&Event) -> bool, secs: u64) -> Event {
        let end = Instant::now() + Duration::from_secs(secs);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let event = self.rx.recv_timeout(left).expect("событие не пришло вовремя");
            if want(&event) {
                return event;
            }
            if let Event::Push(msg) = event {
                self.pushes.push(msg);
            }
        }
    }

    fn call(&mut self, t: &str, data: Value) -> Result<Value, String> {
        self.tag += 1;
        let tag = self.tag;
        self.cmd.send(Cmd::Request { tag, t: t.into(), data }).unwrap();
        match self.until(|e| matches!(e, Event::Reply { tag: x, .. } if *x == tag), 15) {
            Event::Reply { result, .. } => result,
            _ => unreachable!(),
        }
    }

    fn push(&mut self, kind: &str) -> Value {
        self.push_if(kind, |_| true)
    }

    fn push_if(&mut self, kind: &str, ok: impl Fn(&Value) -> bool) -> Value {
        if let Some(i) = self.pushes.iter().position(|m| m["t"] == kind && ok(m)) {
            return self.pushes.remove(i);
        }
        match self.until(|e| matches!(e, Event::Push(m) if m["t"] == kind && ok(m)), 15) {
            Event::Push(m) => m,
            _ => unreachable!(),
        }
    }
}

fn login(rt: &tokio::runtime::Runtime, url: &str, access: &str, codes: &str, email: &str, name: &str) -> String {
    rt.block_on(api::send_code(url, access, email)).expect("код не отправлен");
    let file = std::path::Path::new(codes).join(email);
    let end = Instant::now() + Duration::from_secs(10);
    let code = loop {
        if let Ok(code) = std::fs::read_to_string(&file) {
            break code.trim().to_string();
        }
        assert!(Instant::now() < end, "письмо с кодом не пришло");
        std::thread::sleep(Duration::from_millis(100));
    };
    match rt.block_on(api::login(url, access, email, &code, Some(name))).expect("вход") {
        api::Login::Done { token } => token,
        api::Login::NeedName => panic!("сервер просит имя, хотя оно передано"),
    }
}

#[test]
fn live_server() {
    let (Ok(url), Ok(invite_text), Ok(codes), Ok(dir)) = (
        std::env::var("LOOMAGRAM_TEST_URL"), std::env::var("LOOMAGRAM_TEST_INVITE"),
        std::env::var("LOOMAGRAM_TEST_CODES"), std::env::var("LOOMAGRAM_CLIENT_DATA"),
    ) else {
        eprintln!("живой сервер не задан: проверка пропущена");
        return;
    };
    let _ = dir;
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let inv = invite::parse(&invite_text).unwrap();
    rt.block_on(api::probe(&url, &inv.public_key)).expect("подпись сервера");
    assert!(rt.block_on(api::probe(&url, &"00".repeat(32))).is_err(), "чужой ключ должен отвергаться");

    let token_b = login(&rt, &url, &inv.access_token, &codes, "boris@t.test", "boris");
    let mut b = Client::connect(&rt, &url, &token_b, &inv.public_key);
    std::thread::sleep(Duration::from_millis(1200)); // ключ Бориса публикуется после входа
    let token_a = login(&rt, &url, &inv.access_token, &codes, "anna@t.test", "anna");
    let mut a = Client::connect(&rt, &url, &token_a, &inv.public_key);
    std::thread::sleep(Duration::from_millis(1200));

    // личный чат: сообщение шифруется у Анны и читается у Бориса
    let dm = a.call("open_dm", json!({ "userId": b.me })).unwrap()["channel"].clone();
    let channel = dm["id"].as_i64().unwrap();
    let sent = a.call("send", json!({ "channelId": channel, "text": "Привет от Анны" })).unwrap();
    assert_eq!(sent["message"]["text"], "Привет от Анны");
    assert_eq!(sent["message"]["sealed"], true, "в личном чате сообщение должно быть зашифровано");
    let got = b.push("message");
    assert_eq!(got["message"]["text"], "Привет от Анны");
    assert_eq!(got["message"]["sealed"], true);

    // ответ и правка
    let reply = b.call("send", json!({ "channelId": channel, "text": "Привет, Анна", "replyTo": sent["message"]["id"] })).unwrap();
    assert_eq!(reply["message"]["replyTo"]["text"], "Привет от Анны");
    a.call("edit", json!({ "messageId": sent["message"]["id"], "text": "Привет от Анны (изм.)" })).unwrap();
    let edited = b.push("message_updated");
    assert_eq!(edited["message"]["text"], "Привет от Анны (изм.)");

    // файл: сервер хранит шифр, Борис получает исходные байты
    let payload: Vec<u8> = (0..5000u32).map(|i| (i * 7 % 251) as u8).collect();
    a.tag += 1;
    let tag = a.tag;
    a.cmd.send(Cmd::Upload { tag, channel_id: channel, name: "тест.bin".into(), mime: "application/octet-stream".into(), bytes: payload.clone(), text: String::new(), extra: serde_json::json!({}) }).unwrap();
    let Event::Reply { result, .. } = a.until(|e| matches!(e, Event::Reply { tag: x, .. } if *x == tag), 20) else { unreachable!() };
    let message = result.unwrap()["message"].clone();
    assert_eq!(message["file"]["name"], "тест.bin", "имя файла в личном чате берётся из шифрованного описания");
    let arrived = b.push_if("message", |m| m["message"]["file"].is_object());
    let file = arrived["message"]["file"].clone();
    assert_eq!(file["name"], "тест.bin");
    b.tag += 1;
    let tag = b.tag;
    b.cmd.send(Cmd::Download { tag, file }).unwrap();
    let Event::Bytes { result, .. } = b.until(|e| matches!(e, Event::Bytes { tag: x, .. } if *x == tag), 20) else { unreachable!() };
    assert_eq!(result.unwrap(), payload, "файл должен расшифроваться без искажений");

    // история после переподключения: ключи берутся с диска
    drop(b);
    let mut b2 = Client::connect(&rt, &url, &token_b, &inv.public_key);
    let history = b2.call("history", json!({ "channelId": channel })).unwrap();
    let texts: Vec<&str> = history["messages"].as_array().unwrap().iter().filter_map(|m| m["text"].as_str()).collect();
    assert!(texts.contains(&"Привет от Анны (изм.)") && texts.contains(&"Привет, Анна"), "{texts:?}");

    // звонок: кадры идут через сервер, в личном чате шифруются, а у получателя приходят открытыми
    let (route_a_tx, route_a) = std::sync::mpsc::channel::<Vec<u8>>();
    let (route_b_tx, route_b) = std::sync::mpsc::channel::<Vec<u8>>();
    a.cmd.send(Cmd::Voice { channel_id: Some(channel), route: Some(route_a_tx) }).unwrap();
    b2.cmd.send(Cmd::Voice { channel_id: Some(channel), route: Some(route_b_tx) }).unwrap();
    a.call("voice_join", json!({ "channelId": channel })).unwrap();
    let joined = b2.call("voice_join", json!({ "channelId": channel })).unwrap();
    assert_eq!(joined["participants"].as_array().unwrap().len(), 2);
    let backlog = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let frame = |kind: u8, flags: u8, seq: u32, body: &[u8]| {
        let mut p = vec![kind, flags];
        p.extend(seq.to_be_bytes());
        p.extend(1234.5f64.to_be_bytes());
        p.extend(body);
        p
    };
    for (kind, flags, body) in [(1u8, 1u8, b"opus-frame-from-anna".as_slice()), (2, 1 | 8, &[7u8; 3000][..])] {
        let packet = frame(kind, flags, 7, body);
        a.cmd.send(Cmd::Media { packet: packet.clone(), backlog: backlog.clone() }).unwrap();
        let got = route_b.recv_timeout(Duration::from_secs(5)).expect("кадр не дошёл до Бориса");
        assert_eq!(got[..4], (a.me as u32).to_be_bytes(), "кадр должен быть подписан отправителем");
        assert_eq!(got[4..], packet[..], "кадр должен прийти расшифрованным и без пометки шифрования");
    }
    let packet = frame(1, 1, 8, b"opus-frame-from-boris");
    b2.cmd.send(Cmd::Media { packet: packet.clone(), backlog: backlog.clone() }).unwrap();
    let got = route_a.recv_timeout(Duration::from_secs(5)).expect("кадр не дошёл до Анны");
    assert_eq!(got[4..], packet[..]);
    assert_eq!(backlog.load(std::sync::atomic::Ordering::Relaxed), 0, "счётчик очереди должен вернуться к нулю");
    a.call("voice_leave", json!({})).unwrap();
    b2.call("voice_leave", json!({})).unwrap();

    // группа: обычный текст, реакции, удаление
    let group = a.call("create_chat", json!({ "type": "group", "name": "Тест" })).unwrap()["channel"]["id"].as_i64().unwrap();
    let m = a.call("send", json!({ "channelId": group, "text": "в группе" })).unwrap()["message"].clone();
    assert!(m.get("sealed").is_none(), "в группе шифрования нет");
    a.call("react", json!({ "messageId": m["id"], "emoji": "👍" })).unwrap();
    a.call("delete", json!({ "messageId": m["id"] })).unwrap();

    // отпечаток одинаков у обоих
    a.tag += 1;
    let tag = a.tag;
    a.cmd.send(Cmd::Fingerprint { tag, channel_id: channel }).unwrap();
    let Event::Reply { result: fa, .. } = a.until(|e| matches!(e, Event::Reply { tag: x, .. } if *x == tag), 5) else { unreachable!() };
    b2.tag += 1;
    let tag = b2.tag;
    b2.cmd.send(Cmd::Fingerprint { tag, channel_id: channel }).unwrap();
    let Event::Reply { result: fb, .. } = b2.until(|e| matches!(e, Event::Reply { tag: x, .. } if *x == tag), 5) else { unreachable!() };
    assert_eq!(fa.unwrap()["fingerprint"], fb.unwrap()["fingerprint"]);
    eprintln!("живой сервер: все проверки пройдены");
}

/// Для ручной проверки интерфейса: кладёт готовую сессию в папку данных клиента.
#[test]
fn seed_session() {
    let (Ok(url), Ok(invite), Ok(token)) = (std::env::var("LOOMAGRAM_SEED_URL"), std::env::var("LOOMAGRAM_SEED_INVITE"), std::env::var("LOOMAGRAM_SEED_TOKEN")) else { return };
    crate::config::save_session(&crate::config::Session { invite, url, token });
}
