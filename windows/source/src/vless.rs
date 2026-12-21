use anyhow::{bail, Context, Result};
use base64::Engine;
use std::{
    io::Read,
    time::{Duration, Instant},
};

const MAX_SOURCES: usize = 32;
const MAX_NODES: usize = 64;
const MAX_BODY: u64 = 1024 * 1024;
const FETCH_BUDGET: Duration = Duration::from_secs(5);

/// A VLESS profile supplied as a URI and rendered into a mihomo proxy entry.
/// Only connection parameters are kept. The URI is never written to logs.
pub struct Vless {
    server: String,
    port: u16,
    uuid: String,
    network: String,
    tls: bool,
    servername: Option<String>,
    fingerprint: Option<String>,
    flow: Option<String>,
    encryption: Option<String>,
    skip_cert_verify: bool,
    alpn: Option<Vec<String>>,
    reality_public_key: Option<String>,
    reality_short_id: Option<String>,
    ws_path: Option<String>,
    ws_host: Option<String>,
    h2_path: Option<String>,
    h2_host: Option<String>,
    grpc_service_name: Option<String>,
}

impl Vless {
    pub fn suggested_name(source: &str, index: usize) -> String {
        let fallback = format!("Source {}", index + 1);
        let Ok(url) = reqwest::Url::parse(source) else {
            return fallback;
        };
        if let Some(fragment) = url.fragment().filter(|value| !value.is_empty()) {
            // query_pairs handles percent-encoded UTF-8. Escape form separators
            // because a literal '+' or '&' is ordinary text in a URI fragment.
            let mut decoder = url.clone();
            decoder.set_query(Some(&format!(
                "name={}",
                fragment.replace('+', "%2B").replace('&', "%26")
            )));
            if let Some((_, name)) = decoder.query_pairs().next() {
                let name: String = name.chars().filter(|c| !c.is_control()).take(100).collect();
                if !name.trim().is_empty() {
                    return name.trim().to_owned();
                }
            };
        }
        url.host_str()
            .map(|host| format!("{host}:{}", url.port_or_known_default().unwrap_or(443)))
            .unwrap_or(fallback)
    }

    /// Validates newline-separated VLESS links and HTTP(S) subscription URLs
    /// without downloading subscriptions.
    pub fn validate_sources(input: &str) -> Result<()> {
        let mut count = 0;
        for line in input.lines().map(str::trim).filter(|line| !line.is_empty()) {
            if line.starts_with("vless://") {
                Self::parse(line)?;
            } else {
                let url = reqwest::Url::parse(line).context("Некорректный URL подписки")?;
                if !matches!(url.scheme(), "http" | "https") {
                    bail!("Источник должен быть vless:// или http(s)://");
                }
            }
            count += 1;
        }
        if count == 0 {
            bail!("Добавьте VLESS-ссылку или URL подписки");
        }
        if count > MAX_SOURCES {
            bail!("Слишком много источников VLESS, максимум 32");
        }
        Ok(())
    }

    /// The caller can report a partial subscription failure without exposing the URL.
    pub fn resolve_sources(input: &str) -> Result<(Vec<Self>, usize)> {
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(FETCH_BUDGET)
            .build()
            .context("Не удалось подготовить загрузку подписки")?;
        let deadline = Instant::now() + FETCH_BUDGET;
        let mut result = Vec::new();
        let mut skipped = 0;
        let sources = input.lines().map(str::trim).filter(|line| !line.is_empty());
        let count = sources.clone().take(MAX_SOURCES).count();
        for (index, line) in sources.enumerate() {
            if index >= MAX_SOURCES || result.len() >= MAX_NODES {
                skipped += 1;
                continue;
            }
            let before = result.len();
            if line.starts_with("vless://") {
                if let Ok(profile) = Self::parse(line) {
                    result.push(profile);
                }
            } else if let Some(text) = Self::fetch_subscription(&client, line, deadline) {
                // A large subscription must leave room for every later source.
                let reserved = count - index - 1;
                result.extend(
                    text.lines()
                        .map(str::trim)
                        .filter(|entry| entry.starts_with("vless://"))
                        .filter_map(|entry| Self::parse(entry).ok())
                        .take(MAX_NODES - before - reserved),
                );
            }
            if before == result.len() {
                skipped += 1;
            }
        }
        if result.is_empty() {
            bail!("Не удалось получить серверы. Проверьте ключ или ссылку на подписку.");
        }
        Ok((result, skipped))
    }

    pub fn load_sources(input: &str) -> Result<Vec<Self>> {
        Self::validate_sources(input)?;
        Self::resolve_sources(input).map(|(nodes, _)| nodes)
    }

    fn fetch_subscription(
        client: &reqwest::blocking::Client,
        line: &str,
        deadline: Instant,
    ) -> Option<String> {
        let url = reqwest::Url::parse(line).ok()?;
        if !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        let remaining = deadline.checked_duration_since(Instant::now())?;
        let response = client
            .get(url)
            .header("User-Agent", "warp-unblock")
            .timeout(remaining.min(Duration::from_secs(3)))
            .send()
            .ok()?
            .error_for_status()
            .ok()?;
        if response.content_length().is_some_and(|len| len > MAX_BODY) {
            return None;
        }
        let mut body = String::new();
        response.take(MAX_BODY + 1).read_to_string(&mut body).ok()?;
        if body.len() as u64 > MAX_BODY {
            return None;
        }
        Self::subscription_text(body.trim_start_matches('\u{feff}'))
    }

    fn subscription_text(body: &str) -> Option<String> {
        if body.lines().any(|line| line.trim().starts_with("vless://")) {
            return Some(body.to_owned());
        }
        let compact: String = body.chars().filter(|c| !c.is_whitespace()).collect();
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(&compact)
            .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(&compact))
            .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(&compact))
            .or_else(|_| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(&compact));
        if let Ok(bytes) = decoded {
            if let Ok(text) = String::from_utf8(bytes) {
                if text.lines().any(|line| line.trim().starts_with("vless://")) {
                    return Some(text);
                }
            }
        }
        None
    }

    pub fn parse(input: &str) -> Result<Self> {
        let input = input.trim();
        let url = reqwest::Url::parse(input).context("Некорректная VLESS-ссылка")?;
        if url.scheme() != "vless" {
            bail!("Ожидается ссылка vless://…");
        }
        if url.password().is_some() {
            bail!("В VLESS-ссылке не должно быть пароля");
        }
        let uuid = url.username().trim();
        if uuid.is_empty() || uuid.len() > 128 || uuid.bytes().any(|c| c.is_ascii_whitespace()) {
            bail!("В VLESS-ссылке нет корректного UUID");
        }
        let server = url
            .host_str()
            .filter(|value| !value.is_empty())
            .map(|value| value.trim_start_matches('[').trim_end_matches(']'))
            .filter(|value| !value.is_empty())
            .context("В VLESS-ссылке нет сервера")?;
        let port = url.port().unwrap_or(443);
        if port == 0 {
            bail!("VLESS: неверный порт сервера");
        }
        let value = |name: &str| {
            url.query_pairs()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.into_owned())
                .filter(|value| !value.is_empty())
        };
        let network = value("type")
            .unwrap_or_else(|| "tcp".into())
            .to_ascii_lowercase();
        let network = if network == "raw" {
            "tcp".into()
        } else {
            network
        };
        if !matches!(network.as_str(), "tcp" | "ws" | "grpc" | "h2") {
            bail!("VLESS: неподдерживаемый транспорт");
        }
        let security = value("security").unwrap_or_else(|| "none".into());
        let tls = security.eq_ignore_ascii_case("tls") || security.eq_ignore_ascii_case("reality");
        if security != "none" && !tls {
            bail!("VLESS: неподдерживаемый режим защиты");
        }
        let bool_value = |name: &str| {
            value(name)
                .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        };
        let path = value("path").or_else(|| {
            url.path()
                .strip_prefix('/')
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
        });
        let reality_public_key = value("pbk").or_else(|| value("public-key"));
        let reality_short_id = value("sid").or_else(|| value("short-id"));
        if security.eq_ignore_ascii_case("reality") && reality_public_key.is_none() {
            bail!("VLESS: для reality нужен параметр pbk");
        }
        if security.eq_ignore_ascii_case("reality") {
            let key = reality_public_key.as_deref().unwrap();
            let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(key)
                .context("VLESS: pbk должен быть Base64 URL-safe без padding")?;
            if decoded.len() != 32 {
                bail!("VLESS: pbk должен содержать 32 байта");
            }
            if let Some(short_id) = &reality_short_id {
                if short_id.is_empty()
                    || short_id.len() > 16
                    || short_id.len() % 2 != 0
                    || !short_id.bytes().all(|c| c.is_ascii_hexdigit())
                {
                    bail!("VLESS: sid должен быть hex-строкой до 8 байт");
                }
            }
        }
        let alpn = value("alpn")
            .map(|value| {
                value
                    .split(',')
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .filter(|values| !values.is_empty());
        let h2_path = if network == "h2" { path.clone() } else { None };
        let h2_host = if network == "h2" {
            value("host").or_else(|| value("sni"))
        } else {
            None
        };
        Ok(Self {
            server: server.to_owned(),
            port,
            uuid: uuid.to_owned(),
            network: network.clone(),
            tls,
            servername: value("sni").or_else(|| value("servername")),
            fingerprint: value("fp").or_else(|| value("fingerprint")),
            flow: value("flow"),
            encryption: value("encryption"),
            skip_cert_verify: bool_value("allowInsecure") || bool_value("skip-cert-verify"),
            alpn,
            reality_public_key,
            reality_short_id,
            ws_path: if network == "ws" { path } else { None },
            ws_host: value("host").or_else(|| value("ws-host")),
            h2_path,
            h2_host,
            grpc_service_name: if network == "grpc" {
                value("serviceName").or_else(|| value("service-name"))
            } else {
                None
            },
        })
    }

    fn quote(value: &str) -> String {
        // JSON string literals are valid YAML scalars and correctly escape control
        // characters and backslashes from URI query parameters.
        serde_json::to_string(value).expect("string serialization cannot fail")
    }

    /// Returns an indented `proxies:` child for insertion into config.yaml.
    pub fn yaml_named(&self, name: &str) -> String {
        let mut lines = vec![
            format!("  - name: {name}"),
            "    type: vless".into(),
            format!("    server: {}", Self::quote(&self.server)),
            format!("    port: {}", self.port),
            format!("    uuid: {}", Self::quote(&self.uuid)),
            "    udp: true".into(),
            format!("    network: {}", self.network),
            format!("    tls: {}", self.tls),
        ];
        if let Some(value) = &self.servername {
            lines.push(format!("    servername: {}", Self::quote(value)));
        }
        if let Some(value) = &self.fingerprint {
            lines.push(format!("    client-fingerprint: {}", Self::quote(value)));
        }
        if let Some(value) = &self.flow {
            lines.push(format!("    flow: {}", Self::quote(value)));
        }
        if let Some(value) = &self.encryption {
            lines.push(format!("    encryption: {}", Self::quote(value)));
        }
        if self.skip_cert_verify {
            lines.push("    skip-cert-verify: true".into());
        }
        if let Some(values) = &self.alpn {
            lines.push(format!(
                "    alpn: [{}]",
                values
                    .iter()
                    .map(|value| Self::quote(value))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if self.reality_public_key.is_some() || self.reality_short_id.is_some() {
            lines.push("    reality-opts:".into());
            if let Some(value) = &self.reality_public_key {
                lines.push(format!("      public-key: {}", Self::quote(value)));
            }
            if let Some(value) = &self.reality_short_id {
                lines.push(format!("      short-id: {}", Self::quote(value)));
            }
        }
        if self.network == "ws" {
            lines.push("    ws-opts:".into());
            if let Some(value) = &self.ws_path {
                lines.push(format!("      path: {}", Self::quote(value)));
            }
            if let Some(value) = &self.ws_host {
                lines.push("      headers:".into());
                lines.push(format!("        Host: {}", Self::quote(value)));
            }
        }
        if self.network == "grpc" {
            if let Some(value) = &self.grpc_service_name {
                lines.push("    grpc-opts:".into());
                lines.push(format!("      grpc-service-name: {}", Self::quote(value)));
            }
        }
        if self.network == "h2" {
            lines.push("    h2-opts:".into());
            if let Some(value) = &self.h2_host {
                lines.push(format!("      host: [{}]", Self::quote(value)));
            }
            if let Some(value) = &self.h2_path {
                lines.push(format!("      path: {}", Self::quote(value)));
            }
        }
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_reality_tcp_uri() {
        let profile = Vless::parse(
            "vless://11111111-1111-1111-1111-111111111111@example.com:443?type=tcp&security=reality&sni=www.example.com&fp=chrome&pbk=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA&sid=abcd&flow=xtls-rprx-vision#ai",
        )
        .unwrap();
        let yaml = profile.yaml_named("AI-VLESS-1");
        assert!(yaml.contains("type: vless"));
        assert!(yaml.contains("reality-opts:"));
        assert!(yaml.contains("public-key: \"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\""));
        assert!(yaml.contains("flow: \"xtls-rprx-vision\""));
    }

    #[test]
    fn rejects_non_vless_and_unknown_transport() {
        assert!(Vless::parse("https://example.com").is_err());
        assert!(Vless::parse("vless://id@example.com?type=quic").is_err());
    }

    #[test]
    fn renders_h2_options_and_normalizes_raw_transport() {
        let profile = Vless::parse(
            "vless://id@[2001:db8::1]:443?type=h2&security=tls&path=%2Fedge&host=example.com&alpn=h2,http%2F1.1",
        )
        .unwrap();
        let yaml = profile.yaml_named("AI-VLESS-1");
        assert!(yaml.contains("server: \"2001:db8::1\""));
        assert!(yaml.contains("network: h2"));
        assert!(yaml.contains("h2-opts:"));
        assert!(yaml.contains("path: \"/edge\""));
        assert!(yaml.contains("alpn: [\"h2\", \"http/1.1\"]"));
        let raw = Vless::parse("vless://id@example.com?type=raw").unwrap();
        assert!(raw.yaml_named("AI-VLESS-1").contains("network: tcp"));
    }

    #[test]
    fn validates_multiple_links_and_decodes_subscription() {
        Vless::validate_sources("vless://id@example.com:443\nhttps://sub.example/list\n").unwrap();
        let body = base64::engine::general_purpose::STANDARD
            .encode("vless://id@example.com:443?type=tcp\nvless://id2@example.com:443?type=ws");
        assert_eq!(Vless::subscription_text(&body).unwrap().lines().count(), 2);
    }

    #[test]
    fn suggests_utf8_names_without_changing_punctuation() {
        let value = "vless://id@example.org#%D0%A2%D0%B5%D1%81%D1%82%20A+B&CD%0A";
        assert_eq!(Vless::suggested_name(value, 0), "Тест A+B&CD");
        assert_eq!(
            Vless::suggested_name("https://example.org/secret", 0),
            "example.org:443"
        );
    }

    #[test]
    fn broken_sources_do_not_hide_the_working_ones() {
        let (nodes, skipped) =
            Vless::resolve_sources("vless://bad\nvless://id@example.org:443\nnot a URL\n").unwrap();
        assert_eq!((nodes.len(), skipped), (1, 2));
        let input = "vless://id@example.org:443\n".repeat(MAX_SOURCES + 1);
        assert!(Vless::validate_sources(&input).is_err());
    }

    #[test]
    fn large_subscriptions_leave_room_for_other_sources() {
        use std::{io::Write, net::TcpListener, thread};
        let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://{}/sub", server.local_addr().unwrap());
        let listener = thread::spawn(move || {
            let (mut socket, _) = server.accept().unwrap();
            let _ = socket.read(&mut [0; 1024]);
            let body = "vless://id@first.example:443\n".repeat(MAX_NODES);
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        let (nodes, skipped) =
            Vless::resolve_sources(&format!("{url}\nvless://id@second.example:443")).unwrap();
        listener.join().unwrap();
        assert_eq!((nodes.len(), skipped), (MAX_NODES, 0));
        assert_eq!(nodes.last().unwrap().server, "second.example");
    }
}
