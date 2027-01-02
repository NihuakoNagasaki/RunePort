use crate::{models::Info, network::tunnel::LOCAL};
use http_body_util::{BodyExt, Empty};
use hyper::{Request, body::Bytes, client::conn::http1};
use hyper_util::rt::TokioIo;
use regex::Regex;
use std::{path::Path, sync::LazyLock, time::Duration};
use tokio::{net::TcpStream, time::timeout};
use url::Url;

#[derive(Clone, Debug)]
pub struct Config {
    pub port: u16,
    pub prefix: String,
    pub secure: bool,
    pub upnp: Option<bool>,
    pub admin: Option<bool>,
}
impl Config {
    pub fn read() -> Self {
        Self::at(
            Path::new(&std::env::var_os("LOCALAPPDATA").unwrap_or_default())
                .join("FoundryVTT/Config")
                .as_path(),
        )
    }
    pub fn at(root: &Path) -> Self {
        let mut c = Self {
            port: 30000,
            prefix: String::new(),
            secure: false,
            upnp: None,
            admin: None,
        };
        if let Some(v) = std::fs::read_to_string(root.join("options.json"))
            .ok()
            .and_then(|s| {
                serde_json::from_str::<serde_json::Value>(s.trim_start_matches('\u{feff}')).ok()
            })
            .filter(|v| v.is_object())
        {
            c.port = v["port"]
                .as_u64()
                .filter(|n| (1..=65535).contains(n))
                .unwrap_or(30000) as u16;
            c.prefix = v["routePrefix"]
                .as_str()
                .filter(|s| {
                    s.len() <= 64
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                })
                .unwrap_or_default()
                .into();
            c.secure = ["sslKey", "sslCert"]
                .iter()
                .all(|k| v[*k].as_str().is_some_and(|s| !s.is_empty()));
            c.upnp = Some(v["upnp"] != false);
            c.admin = Some(root.join("admin.txt").metadata().is_ok_and(|m| m.len() > 0));
        }
        c
    }
    pub fn warning(&self) -> String {
        let mut warnings = Vec::new();
        if self.upnp == Some(true) {
            warnings.push(format!(
                "В Foundry включён UPnP. Роутер может открыть порт {} для всех.",
                self.port
            ));
        }
        if self.upnp.is_none() {
            warnings.push("Настройки Foundry не найдены. Проверьте порт и UPnP вручную.".into());
        }
        if self.admin == Some(false) {
            warnings.push("Проверьте пароль администратора Foundry.".into());
        }
        warnings.join(" ")
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Game,
    Setup,
    Offline,
    Slow,
    Unknown,
}
use Status::*;

pub fn game_path(target: &str, prefix: &str) -> Option<String> {
    let raw = target.split('?').next()?;
    if !raw.starts_with('/') {
        return None;
    }
    for (i, c) in raw.bytes().enumerate() {
        if c == b'%' {
            let pair = raw.as_bytes().get(i + 1..i + 3)?;
            if !pair.iter().all(u8::is_ascii_hexdigit)
                || [b"2f", b"5c", b"25"]
                    .iter()
                    .any(|a| pair.eq_ignore_ascii_case(*a))
            {
                return None;
            }
        }
    }
    let decoded = percent_encoding::percent_decode_str(raw)
        .decode_utf8()
        .ok()?;
    if decoded
        .bytes()
        .any(|c| c.is_ascii_control() || b"\\#?".contains(&c))
        || decoded.contains("//")
        || decoded.split('/').any(|p| matches!(p, "." | ".."))
    {
        return None;
    }
    let path = if prefix.is_empty() {
        decoded.as_ref()
    } else {
        let p = decoded.strip_prefix('/')?.strip_prefix(prefix)?;
        if p.is_empty() {
            "/"
        } else if p.starts_with('/') {
            p
        } else {
            return None;
        }
    };
    Some(path.to_ascii_lowercase())
}
pub fn management(path: &str) -> bool {
    let mut parts = path
        .split('/')
        .skip(1)
        .map(|p| p.split(';').next().unwrap_or_default());
    let mut segment = parts.next().unwrap_or_default();
    if segment == "api" {
        segment = parts.next().unwrap_or_default();
    }
    matches!(
        segment,
        "setup" | "auth" | "license" | "update" | "admin" | "shutdown"
    )
}
pub fn game_page(path: &str) -> bool {
    matches!(
        path.trim_end_matches('/'),
        "/join" | "/game" | "/players" | "/stream"
    )
}

// Inspect complete navigation documents before exposing any bytes to a guest.
// Large media and module assets are streamed separately by the gateway.
pub const MAX_PAGE_BYTES: usize = 1024 * 1024;
pub(crate) async fn read_page(
    body: &mut hyper::body::Incoming,
) -> Result<Option<Vec<u8>>, hyper::Error> {
    let mut buf = Vec::new();
    while let Some(frame) = body.frame().await {
        if let Ok(data) = frame?.into_data() {
            if data.len() > MAX_PAGE_BYTES - buf.len() {
                return Ok(None);
            }
            buf.extend_from_slice(&data);
        }
    }
    Ok(Some(buf))
}
pub fn redirect(location: &str, info: &Info, same_origin: bool) -> Option<String> {
    let base = Url::parse(&info.url("127.0.0.1", info.port)).ok()?;
    let url = base.join(location).ok()?;
    if same_origin && url.origin() != base.origin() {
        return None;
    }
    game_path(url.path(), &info.prefix)
}
pub fn classify(body: &[u8]) -> Status {
    static SETUP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)<(?:body|main|form)\b[^>]*(?:id|data-view)\s*=\s*["'](?:setup|auth|license|update)["']|<body\b[^>]*class\s*=\s*["'][^"']*\b(?:setup|license|auth)\b|<title[^>]*>[^<]*(?:Foundry[^<]*(?:Setup|License)|(?:Setup|License)[^<]*Foundry)[^<]*</title>"#).unwrap()
    });
    static GAME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)<(?:body|main|form)\b[^>]*(?:id|data-view)\s*=\s*["'](?:game|join|players|stream)["']"#).unwrap()
    });
    let s = String::from_utf8_lossy(body);
    if SETUP.is_match(&s) {
        Setup
    } else if GAME.is_match(&s) {
        Game
    } else {
        Unknown
    }
}
async fn check(info: &Info) -> anyhow::Result<Status> {
    let stream = match TcpStream::connect((LOCAL, info.port)).await {
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => return Ok(Offline),
        result => result?,
    };
    let (mut client, connection) = http1::handshake(TokioIo::new(stream)).await?;
    tokio::spawn(connection);
    let url = Url::parse(&info.url("127.0.0.1", info.port))?;
    let req = Request::get(url.path())
        .header("host", format!("127.0.0.1:{}", info.port))
        .header("connection", "close")
        .body(Empty::<Bytes>::new())?;
    let mut res = client.send_request(req).await?;
    if matches!(res.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
        let path = res
            .headers()
            .get("location")
            .and_then(|h| h.to_str().ok())
            .and_then(|s| redirect(s, info, true));
        return Ok(match path.as_deref() {
            Some(p) if management(p) => Setup,
            Some(p) if game_page(p) => Game,
            _ => Unknown,
        });
    }
    if res.status() != 200 {
        return Ok(Unknown);
    }
    Ok(read_page(res.body_mut())
        .await?
        .map_or(Unknown, |buf| classify(&buf)))
}
pub async fn probe(info: &Info) -> Status {
    if info.secure {
        return Unknown;
    }
    timeout(Duration::from_secs(15), check(info))
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or(Slow)
}
