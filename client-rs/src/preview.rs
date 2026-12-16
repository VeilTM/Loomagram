//! Заголовок и описание страницы по ссылке из сообщения. Ходит только в открытый интернет:
//! ссылку мог подсунуть собеседник, и она не должна доставать до роутера или программ на этом устройстве.
use serde_json::{json, Value};
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    time::Duration,
};

const LIMIT: usize = 256 * 1024;

fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(a == 0 || a == 10 || a == 127 || a >= 224
        || a == 26 // Radmin VPN раздаёт друзьям адреса 26.x.x.x
        || (a == 100 && (64..128).contains(&b))
        || (a == 169 && b == 254)
        || (a == 172 && (16..32).contains(&b))
        || (a == 192 && b == 168)
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (18..20).contains(&b)))
}

fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => public_v4(v4),
        // только обычные глобальные адреса: остальные диапазоны ведут внутрь сети или в туннели
        IpAddr::V6(v6) => (v6.segments()[0] & 0xe000) == 0x2000 && v6.segments()[0] != 0x2002,
    }
}

/// Первая ссылка в тексте.
pub fn first_link(text: &str) -> Option<&str> {
    text.split_whitespace().find(|w| (w.starts_with("http://") || w.starts_with("https://")) && w.len() <= 500)
}

/// Из браузера чужие страницы читать нельзя: карточки ссылок там не делаются.
#[cfg(target_arch = "wasm32")]
async fn download(_url: &str) -> Option<String> {
    None
}

#[cfg(not(target_arch = "wasm32"))]
async fn download(url: &str) -> Option<String> {
    let mut url = reqwest::Url::parse(url).ok()?;
    for _ in 0..4 {
        if !matches!(url.scheme(), "http" | "https") || url.port().is_some() || !url.username().is_empty() || url.password().is_some() {
            return None;
        }
        let host = url.host_str()?.trim_start_matches('[').trim_end_matches(']').to_string();
        let addresses: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), url.port_or_known_default()?)).await.ok()?.collect();
        if addresses.is_empty() || !addresses.iter().all(|a| public(a.ip())) {
            return None;
        }
        // соединяемся ровно с проверенным адресом: подмена DNS между проверкой и запросом не поможет
        let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).no_proxy().resolve(&host, addresses[0]).user_agent("Loomagram-preview").build().ok()?;
        let mut response = client.get(url.clone()).header("Accept", "text/html").send().await.ok()?;
        if response.status().is_redirection() {
            url = url.join(response.headers().get("location")?.to_str().ok()?).ok()?;
            continue;
        }
        let html = response.headers().get("content-type").and_then(|v| v.to_str().ok()).map_or(false, |v| v.to_lowercase().starts_with("text/html"));
        if !response.status().is_success() || !html {
            return None;
        }
        let mut body = vec![];
        while body.len() < LIMIT {
            match response.chunk().await.ok()? {
                Some(chunk) => body.extend_from_slice(&chunk),
                None => break,
            }
        }
        return Some(String::from_utf8_lossy(&body).into_owned());
    }
    None
}

fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let code = rest.find(';').filter(|end| *end <= 10).map(|end| (&rest[1..end], end));
        let ch = code.and_then(|(code, _)| match code {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            "mdash" => Some('—'),
            "ndash" => Some('–'),
            "laquo" => Some('«'),
            "raquo" => Some('»'),
            _ if code.starts_with("#x") || code.starts_with("#X") => u32::from_str_radix(&code[2..], 16).ok().and_then(char::from_u32),
            _ if code.starts_with('#') => code[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        });
        match (ch, code) {
            (Some(ch), Some((_, end))) => {
                out.push(ch);
                rest = &rest[end + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Значение атрибута внутри тега.
fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(found) = lower[from..].find(name) {
        let at = from + found;
        from = at + name.len();
        if !lower[..at].ends_with(char::is_whitespace) {
            continue;
        }
        let value = tag[from..].trim_start().strip_prefix('=')?.trim_start();
        let quote = value.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        return value[1..].split(quote).next();
    }
    None
}

/// -> (заголовок, описание)
fn extract(html: &str) -> Option<(String, String)> {
    let lower = html.to_ascii_lowercase();
    let (mut og_title, mut og_description, mut description) = (None, None, None);
    for (at, _) in lower.match_indices("<meta") {
        let Some(end) = html[at..].find('>') else { continue };
        let tag = &html[at..at + end];
        let Some(content) = attr(tag, "content") else { continue };
        match attr(tag, "property").or_else(|| attr(tag, "name")).map(str::to_ascii_lowercase).as_deref() {
            Some("og:title") => og_title = og_title.or(Some(content)),
            Some("og:description") => og_description = og_description.or(Some(content)),
            Some("description") => description = description.or(Some(content)),
            _ => {}
        }
    }
    let plain = lower.find("<title").and_then(|at| {
        let open = at + lower[at..].find('>')? + 1;
        let close = open + lower[open..].find("</title")?;
        Some(&html[open..close])
    });
    let title = unescape(og_title.or(plain)?);
    let description = unescape(og_description.or(description).unwrap_or(""));
    (!title.is_empty()).then(|| (title.chars().take(140).collect(), description.chars().take(240).collect()))
}

/// -> {url, title, description}; не дольше четырёх секунд, чтобы не задерживать отправку.
pub async fn fetch(url: String) -> Option<Value> {
    #[cfg(not(target_arch = "wasm32"))]
    let html = tokio::time::timeout(Duration::from_secs(4), download(&url)).await.ok()??;
    #[cfg(target_arch = "wasm32")]
    let html = download(&url).await?;
    let (title, description) = extract(&html)?;
    Some(json!({ "url": url, "title": title, "description": description }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inner_addresses_are_refused() {
        for ip in ["127.0.0.1", "10.0.0.1", "192.168.1.1", "172.20.0.1", "169.254.1.1", "26.1.2.3", "::1", "fe80::1", "fc00::1", "::ffff:192.168.1.1"] {
            assert!(!public(ip.parse().unwrap()), "{ip}");
        }
        assert!(public("93.184.216.34".parse().unwrap()) && public("2606:2800:220:1::1".parse().unwrap()));
    }

    #[test]
    fn title_and_description_are_read() {
        let html = r#"<head><title>Старый</title><meta content="Про &laquo;нас&raquo;" property="og:title"><meta name="description" content='A &amp; B'></head>"#;
        assert_eq!(extract(html), Some(("Про «нас»".into(), "A & B".into())));
        assert_eq!(extract("<title>Только заголовок</title>"), Some(("Только заголовок".into(), String::new())));
        assert_eq!(extract("<p>пусто</p>"), None);
    }

    #[test]
    fn link_is_found() {
        assert_eq!(first_link("смотри https://loomagram.site сюда"), Some("https://loomagram.site"));
        assert_eq!(first_link("без ссылок"), None);
    }
}
