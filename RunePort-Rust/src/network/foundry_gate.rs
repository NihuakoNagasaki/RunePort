use crate::{
    foundry::{self, Status},
    models::Info,
    network::tunnel::LOCAL,
};
use anyhow::{Result, ensure};
use bytes::Bytes;
use http_body_util::{BodyExt, Full, combinators::UnsyncBoxBody};
use hyper::{
    HeaderMap, Request, Response,
    body::{Body, Frame, Incoming},
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use parking_lot::Mutex;
use std::{
    convert::Infallible,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{self, AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::{Instant, sleep, timeout},
};
use tokio_util::sync::CancellationToken;

type Payload = UnsyncBoxBody<Bytes, hyper::Error>;
type Reply = Response<Payload>;

fn clean(headers: &mut HeaderMap, upgrade: bool) {
    let skip: Vec<_> = headers
        .get_all("connection")
        .iter()
        .filter_map(|s| s.to_str().ok())
        .flat_map(|s| s.split(','))
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    for name in skip {
        if name != "upgrade" {
            headers.remove(name);
        }
    }
    for name in [
        "connection",
        "proxy-connection",
        "keep-alive",
        "te",
        "trailer",
        "transfer-encoding",
        "proxy-authenticate",
        "proxy-authorization",
        "forwarded",
    ] {
        headers.remove(name);
    }
    let keys: Vec<_> = headers
        .keys()
        .filter(|n| n.as_str().starts_with("x-forwarded-"))
        .cloned()
        .collect();
    for k in keys {
        headers.remove(k);
    }
    if upgrade {
        headers.insert("connection", "Upgrade".parse().unwrap());
    } else {
        headers.remove("upgrade");
    }
}
fn deny(code: u16) -> Reply {
    let msg = if code == 403 {
        "RunePort: Foundry Setup is not shared."
    } else {
        "RunePort: Foundry is not ready."
    };
    Response::builder()
        .status(code)
        .header("cache-control", "no-store")
        .header("content-type", "text/plain; charset=utf-8")
        .body(
            Full::new(Bytes::from_static(msg.as_bytes()))
                .map_err(|x| match x {})
                .boxed_unsync(),
        )
        .unwrap()
}

#[derive(Default)]
pub struct Activity {
    since: Option<Instant>,
    offline: u8,
}
impl Activity {
    pub fn data(&mut self) {
        if self.since.is_some() {
            self.since = Some(Instant::now())
        }
    }
    pub fn update(&mut self, status: Status, periodic: bool) -> bool {
        if status == Status::Game {
            *self = Self::default();
            return false;
        }
        let since = self.since.get_or_insert_with(Instant::now);
        if periodic {
            self.offline = if status == Status::Offline {
                self.offline.saturating_add(1)
            } else {
                0
            };
        }
        status == Status::Setup
            || self.offline >= 2
            || (periodic && since.elapsed() >= Duration::from_secs(90))
    }
}

// Preserve streaming and backpressure, including when inspecting navigation HTML.
struct Forward {
    first: Option<Bytes>,
    body: Incoming,
    polling: Option<Arc<Mutex<Activity>>>,
}
impl Body for Forward {
    type Data = Bytes;
    type Error = hyper::Error;
    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
        if let Some(b) = self.first.take() {
            return Poll::Ready(Some(Ok(Frame::data(b))));
        }
        let result = Pin::new(&mut self.body).poll_frame(cx);
        if matches!(result, Poll::Ready(None))
            || (matches!(result, Poll::Ready(Some(Ok(_)))) && self.body.is_end_stream())
        {
            if let Some(activity) = self.polling.take() {
                activity.lock().data();
            }
        }
        result
    }
}

struct Gate {
    info: Info,
    stop: CancellationToken,
    reason: Arc<Mutex<String>>,
    state: tokio::sync::Mutex<(Status, Instant)>,
    activity: Arc<Mutex<Activity>>,
}
impl Gate {
    async fn inspect(&self, periodic: bool, force: bool) -> Status {
        let mut state = self.state.lock().await;
        if self.stop.is_cancelled() {
            return Status::Setup;
        }
        if !force && state.1.elapsed() < Duration::from_secs(1) {
            return state.0;
        }
        let status = foundry::probe(&self.info).await;
        *state = (status, Instant::now());
        if self.activity.lock().update(status, periodic) {
            *self.reason.lock() = if status == Status::Setup {
                "Foundry перешёл в Setup. Лобби закрыто."
            } else {
                "Foundry перестал отвечать. Лобби закрыто."
            }
            .into();
            self.stop.cancel();
        }
        status
    }
    async fn proxy(self: Arc<Self>, mut req: Request<Incoming>) -> Result<Reply> {
        let Some(path) = foundry::game_path(&req.uri().to_string(), &self.info.prefix) else {
            return Ok(deny(403));
        };
        if foundry::management(&path) || req.method() == hyper::Method::CONNECT {
            return Ok(deny(403));
        }
        let upgrade = req.headers().contains_key("upgrade");
        if upgrade
            && (req.method() != hyper::Method::GET
                || !req.headers()["upgrade"]
                    .as_bytes()
                    .eq_ignore_ascii_case(b"websocket"))
        {
            return Ok(deny(403));
        }
        let socket = path.trim_end_matches('/') == "/socket.io";
        let query = url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes());
        let polling = socket
            && query
                .clone()
                .any(|(k, v)| k == "transport" && v == "polling")
            && query.clone().any(|(k, v)| k == "sid" && !v.is_empty());
        let nav =
            matches!(path.trim_end_matches('/'), "" | "/join" | "/game") || (socket && !polling);
        if (nav || upgrade) && self.inspect(false, false).await != Status::Game {
            return Ok(deny(503));
        }
        let client_upgrade = upgrade.then(|| hyper::upgrade::on(&mut req));
        clean(req.headers_mut(), upgrade);
        if nav {
            req.headers_mut()
                .insert("accept-encoding", "identity".parse()?);
        }
        let stream = TcpStream::connect((LOCAL, self.info.port)).await?;
        let (mut client, connection) =
            hyper::client::conn::http1::handshake(TokioIo::new(stream)).await?;
        let cancel = self.stop.clone();
        tokio::spawn(async move {
            tokio::select! {_=cancel.cancelled()=>{},_=connection.with_upgrades()=>{}}
        });
        let mut res = client.send_request(req).await?;
        if res
            .headers()
            .get("location")
            .and_then(|h| h.to_str().ok())
            .and_then(|s| foundry::redirect(s, &self.info, false))
            .is_some_and(|p| foundry::management(&p))
        {
            tokio::spawn(async move {
                self.inspect(false, true).await;
            });
            return Ok(deny(403));
        }
        if let Some(down) = client_upgrade {
            ensure!(
                res.status() == 101
                    && res
                        .headers()
                        .get("upgrade")
                        .is_some_and(|s| s.as_bytes().eq_ignore_ascii_case(b"websocket")),
                "WebSocket отклонён"
            );
            let up = hyper::upgrade::on(&mut res);
            let stop = self.stop.clone();
            let activity = self.activity.clone();
            tokio::spawn(async move {
                let ws = async {
                    let (a, b) = tokio::try_join!(down, up)?;
                    let (mut ar, mut aw) = io::split(TokioIo::new(a));
                    let (mut br, mut bw) = io::split(TokioIo::new(b));
                    let replies = async {
                        let mut buf = vec![0; 65536];
                        loop {
                            let n = br.read(&mut buf).await?;
                            if n == 0 {
                                break;
                            }
                            activity.lock().data();
                            aw.write_all(&buf[..n]).await?;
                        }
                        Ok::<_, io::Error>(())
                    };
                    tokio::select! {_=io::copy(&mut ar,&mut bw)=>{},_=replies=>{}}
                    Ok::<_, anyhow::Error>(())
                };
                tokio::select! {_=stop.cancelled()=>{},_=ws=>{}}
            });
        } else if res.status() == 101 {
            return Ok(deny(403));
        }
        clean(res.headers_mut(), upgrade);
        let (parts, mut body) = res.into_parts();
        let mut first = None;
        if nav
            && parts.headers.get("content-type").is_some_and(|v| {
                v.to_str()
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .starts_with("text/html")
            })
        {
            if parts
                .headers
                .get("content-encoding")
                .is_some_and(|v| v != "identity")
            {
                return Ok(deny(403));
            }
            let mut buf = Vec::new();
            while buf.len() < 65536 {
                let Some(frame) = body.frame().await else {
                    break;
                };
                if let Ok(bytes) = frame?.into_data() {
                    buf.extend_from_slice(&bytes);
                }
            }
            if foundry::classify(&buf) == Status::Setup {
                tokio::spawn(async move {
                    self.inspect(false, true).await;
                });
                return Ok(deny(403));
            }
            if !buf.is_empty() {
                first = Some(buf.into());
            }
        }
        let polling = (polling && parts.status.is_success()).then(|| self.activity.clone());
        Ok(Response::from_parts(
            parts,
            Forward {
                first,
                body,
                polling,
            }
            .boxed_unsync(),
        ))
    }
}

pub async fn start(info: Info, stop: CancellationToken, reason: Arc<Mutex<String>>) -> Result<u16> {
    let listener = TcpListener::bind((LOCAL, 0)).await?;
    let port = listener.local_addr()?.port();
    let gate = Arc::new(Gate {
        info,
        stop: stop.clone(),
        reason,
        state: tokio::sync::Mutex::new((Status::Game, Instant::now())),
        activity: Default::default(),
    });
    let monitor = gate.clone();
    tokio::spawn(async move {
        let watch = async {
            loop {
                sleep(Duration::from_secs(3)).await;
                monitor.inspect(true, true).await;
            }
        };
        tokio::select! {_=monitor.stop.cancelled()=>{},_=watch=>{}}
    });
    tokio::spawn(async move {
        loop {
            let result = tokio::select! {_=stop.cancelled()=>break,r=listener.accept()=>r};
            let Ok((socket, _)) = result else {
                stop.cancel();
                break;
            };
            let g = gate.clone();
            let cancel = stop.clone();
            tokio::spawn(async move {
                let service = service_fn(move |req| {
                    let g = g.clone();
                    async move {
                        let response = timeout(Duration::from_secs(120), g.proxy(req))
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .unwrap_or_else(|| deny(503));
                        Ok::<_, Infallible>(response)
                    }
                });
                let conn = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(socket), service)
                    .with_upgrades();
                tokio::select! {_=cancel.cancelled()=>{},_=conn=>{}}
            });
        }
    });
    Ok(port)
}
