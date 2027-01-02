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
use hyper_util::rt::{TokioIo, TokioTimer};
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
    sync::{Notify, OwnedSemaphorePermit, Semaphore},
    time::{Instant, sleep, timeout},
};
use tokio_util::sync::{CancellationToken, DropGuard};

type Payload = UnsyncBoxBody<Bytes, hyper::Error>;
type Reply = Response<Payload>;

const MAX_CONNECTIONS: usize = 192;
const HEADER_TIMEOUT: Duration = Duration::from_secs(15);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
const HTTP_IDLE: Duration = Duration::from_secs(125);
const WS_IDLE: Duration = Duration::from_secs(180);

// The same slot stays occupied across keep-alive requests and a WebSocket upgrade.
struct ConnectionSlot {
    _permit: OwnedSemaphorePermit,
    progress: Notify,
}
impl ConnectionSlot {
    async fn idle(&self, duration: Duration) {
        while timeout(duration, self.progress.notified()).await.is_ok() {}
    }
}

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

// Stream responses under backpressure. Dropping the body also cancels the upstream.
struct Forward {
    body: Incoming,
    slot: Arc<ConnectionSlot>,
    _upstream: DropGuard,
    polling: Option<Arc<Mutex<Activity>>>,
}
impl Body for Forward {
    type Data = Bytes;
    type Error = hyper::Error;
    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
        let result = Pin::new(&mut self.body).poll_frame(cx);
        if matches!(&result, Poll::Ready(Some(Ok(frame))) if frame.data_ref().is_some_and(|b| !b.is_empty()))
        {
            self.slot.progress.notify_one();
        }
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
    recheck: Notify,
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
    async fn proxy(
        self: Arc<Self>,
        mut req: Request<Incoming>,
        slot: Arc<ConnectionSlot>,
    ) -> Result<Reply> {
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
        let nav = path == "/" || foundry::game_page(&path) || (socket && !polling);
        if (nav || upgrade) && self.inspect(false, false).await != Status::Game {
            return Ok(deny(503));
        }
        let client_upgrade = upgrade.then(|| hyper::upgrade::on(&mut req));
        clean(req.headers_mut(), upgrade);
        if nav {
            req.headers_mut().remove("range");
            req.headers_mut().remove("if-range");
            req.headers_mut()
                .insert("accept-encoding", "identity".parse()?);
        }
        let document = nav && !socket && req.method() != hyper::Method::HEAD;
        let stream = TcpStream::connect((LOCAL, self.info.port)).await?;
        let (mut client, connection) =
            hyper::client::conn::http1::handshake(TokioIo::new(stream)).await?;
        let cancel = self.stop.child_token();
        let upstream = cancel.clone().drop_guard();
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
            self.recheck.notify_one();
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
                let _upstream = upstream;
                let ws = async {
                    let (a, b) = tokio::try_join!(down, up)?;
                    let (ar, aw) = io::split(TokioIo::new(a));
                    let (br, bw) = io::split(TokioIo::new(b));
                    tokio::select! {
                        _ = ws_copy(ar, bw, &slot, None) => {},
                        _ = ws_copy(br, aw, &slot, Some(&activity)) => {},
                    }
                    Ok::<_, anyhow::Error>(())
                };
                tokio::select! {
                    _ = stop.cancelled() => {},
                    _ = slot.idle(WS_IDLE) => {},
                    _ = ws => {},
                }
            });
            clean(res.headers_mut(), true);
            return Ok(res.map(|body| body.boxed_unsync()));
        } else if res.status() == 101 {
            return Ok(deny(403));
        }
        clean(res.headers_mut(), false);
        let (parts, mut body) = res.into_parts();
        if nav
            && parts.headers.get("content-type").is_none_or(|v| {
                let mime = v
                    .to_str()
                    .unwrap_or("")
                    .split(';')
                    .next()
                    .unwrap_or("")
                    .trim();
                mime.is_empty()
                    || mime.eq_ignore_ascii_case("text/html")
                    || mime.eq_ignore_ascii_case("application/xhtml+xml")
            })
        {
            if parts
                .headers
                .get("content-encoding")
                .is_some_and(|v| v != "identity")
            {
                return Ok(deny(403));
            }
            let Some(buf) = foundry::read_page(&mut body).await? else {
                return Ok(deny(403));
            };
            let status = foundry::classify(&buf);
            if status == Status::Setup {
                self.recheck.notify_one();
                return Ok(deny(403));
            }
            if document && parts.status == 200 && status != Status::Game {
                return Ok(deny(403));
            }
            return Ok(Response::from_parts(
                parts,
                Full::new(Bytes::from(buf))
                    .map_err(|x| match x {})
                    .boxed_unsync(),
            ));
        }
        let polling = (polling && parts.status.is_success()).then(|| self.activity.clone());
        Ok(Response::from_parts(
            parts,
            Forward {
                body,
                slot,
                _upstream: upstream,
                polling,
            }
            .boxed_unsync(),
        ))
    }
}

async fn ws_copy(
    mut reader: impl io::AsyncRead + Unpin,
    mut writer: impl io::AsyncWrite + Unpin,
    slot: &ConnectionSlot,
    activity: Option<&Mutex<Activity>>,
) -> io::Result<()> {
    let mut buf = vec![0; 65536];
    loop {
        let n = reader.read(&mut buf).await?;
        if n == 0 {
            return Ok(());
        }
        timeout(Duration::from_secs(60), writer.write_all(&buf[..n])).await??;
        slot.progress.notify_one();
        if let Some(activity) = activity {
            activity.lock().data();
        }
    }
}

pub async fn start(info: Info, stop: CancellationToken, reason: Arc<Mutex<String>>) -> Result<u16> {
    start_limited(info, stop, reason, MAX_CONNECTIONS).await
}

async fn start_limited(
    info: Info,
    stop: CancellationToken,
    reason: Arc<Mutex<String>>,
    limit: usize,
) -> Result<u16> {
    let listener = TcpListener::bind((LOCAL, 0)).await?;
    let port = listener.local_addr()?.port();
    let gate = Arc::new(Gate {
        info,
        stop: stop.clone(),
        reason,
        state: tokio::sync::Mutex::new((Status::Game, Instant::now())),
        activity: Default::default(),
        recheck: Notify::new(),
    });
    let monitor = gate.clone();
    tokio::spawn(async move {
        let watch = async {
            let periodic = sleep(Duration::from_secs(3));
            tokio::pin!(periodic);
            loop {
                tokio::select! {
                    biased;
                    _ = &mut periodic => {
                        monitor.inspect(true, true).await;
                        periodic.as_mut().reset(Instant::now() + Duration::from_secs(3));
                    }
                    _ = monitor.recheck.notified() => {
                        monitor.inspect(false, true).await;
                        sleep(Duration::from_millis(250)).await;
                    }
                }
            }
        };
        tokio::select! {_=monitor.stop.cancelled()=>{},_=watch=>{}}
    });
    tokio::spawn(async move {
        let slots = Arc::new(Semaphore::new(limit));
        loop {
            let result = tokio::select! {_=stop.cancelled()=>break,r=listener.accept()=>r};
            let Ok((socket, _)) = result else {
                stop.cancel();
                break;
            };
            let Ok(permit) = slots.clone().try_acquire_owned() else {
                // Never queue accepted sockets when all connection slots are busy.
                continue;
            };
            let slot = Arc::new(ConnectionSlot {
                _permit: permit,
                progress: Notify::new(),
            });
            let g = gate.clone();
            let cancel = stop.clone();
            tokio::spawn(async move {
                let watchdog = slot.clone();
                let service = service_fn(move |req| {
                    let g = g.clone();
                    let slot = slot.clone();
                    async move {
                        slot.progress.notify_one();
                        let response = timeout(REQUEST_TIMEOUT, g.proxy(req, slot.clone()))
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .unwrap_or_else(|| deny(503));
                        slot.progress.notify_one();
                        Ok::<_, Infallible>(response)
                    }
                });
                let conn = hyper::server::conn::http1::Builder::new()
                    .timer(TokioTimer::new())
                    .header_read_timeout(HEADER_TIMEOUT)
                    .serve_connection(TokioIo::new(socket), service)
                    .with_upgrades();
                tokio::select! {
                    _ = cancel.cancelled() => {},
                    _ = watchdog.idle(HTTP_IDLE) => {},
                    _ = conn => {},
                }
            });
        }
    });
    Ok(port)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Kind;
    use tokio::time::{advance, pause, resume};

    fn info(port: u16) -> Info {
        Info {
            port,
            name: "Game".into(),
            kind: Kind::Foundry,
            prefix: String::new(),
            locked: false,
            secure: false,
        }
    }

    async fn assert_closed(socket: &mut TcpStream) {
        let mut b = [0; 1];
        let result = timeout(Duration::from_secs(2), socket.read(&mut b))
            .await
            .expect("socket remained open");
        assert!(matches!(result, Ok(0) | Err(_)));
    }

    #[tokio::test]
    async fn capacity_and_header_timeout_release_slot() {
        let server = TcpListener::bind((LOCAL, 0)).await.unwrap();
        let stop = CancellationToken::new();
        let port = start_limited(
            info(server.local_addr().unwrap().port()),
            stop.clone(),
            Default::default(),
            1,
        )
        .await
        .unwrap();
        let mut first = TcpStream::connect((LOCAL, port)).await.unwrap();
        first
            .write_all(b"GET /setup HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        let mut reply = [0; 12];
        first.read_exact(&mut reply).await.unwrap();
        assert_eq!(&reply, b"HTTP/1.1 403");
        let mut second = TcpStream::connect((LOCAL, port)).await.unwrap();
        assert_closed(&mut second).await;
        first.write_all(b"GET / HTTP/1.1\r\nHost: ").await.unwrap();
        sleep(Duration::from_millis(40)).await;
        pause();
        advance(HEADER_TIMEOUT + Duration::from_secs(1)).await;
        resume();
        let mut rest = Vec::new();
        let _ = timeout(Duration::from_secs(2), first.read_to_end(&mut rest))
            .await
            .expect("headers did not expire");
        let mut third = TcpStream::connect((LOCAL, port)).await.unwrap();
        third
            .write_all(b"GET /setup HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        third.read_exact(&mut reply).await.unwrap();
        assert_eq!(&reply, b"HTTP/1.1 403");
        stop.cancel();
    }

    #[tokio::test]
    async fn stalled_asset_body_closes_both_sockets() {
        let server = TcpListener::bind((LOCAL, 0)).await.unwrap();
        let stop = CancellationToken::new();
        let port = start(
            info(server.local_addr().unwrap().port()),
            stop.clone(),
            Default::default(),
        )
        .await
        .unwrap();
        let mut guest = TcpStream::connect((LOCAL, port)).await.unwrap();
        guest
            .write_all(b"GET /asset HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let (mut upstream, _) = server.accept().await.unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            request.push(upstream.read_u8().await.unwrap());
        }
        upstream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nabc")
            .await
            .unwrap();
        let mut response = Vec::new();
        while !response.ends_with(b"abc") {
            response.push(guest.read_u8().await.unwrap());
        }
        pause();
        advance(HTTP_IDLE + Duration::from_secs(1)).await;
        resume();
        assert_closed(&mut guest).await;
        assert_closed(&mut upstream).await;
        assert!(!stop.is_cancelled());
        stop.cancel();
    }

    #[tokio::test(start_paused = true)]
    async fn websocket_progress_renews_idle_deadline() {
        let slot = ConnectionSlot {
            _permit: Arc::new(Semaphore::new(1)).acquire_owned().await.unwrap(),
            progress: Notify::new(),
        };
        let idle = slot.idle(WS_IDLE);
        tokio::pin!(idle);
        for _ in 0..3 {
            assert!(timeout(WS_IDLE / 2, &mut idle).await.is_err());
            slot.progress.notify_one();
        }
        timeout(WS_IDLE + Duration::from_secs(1), idle)
            .await
            .unwrap();
    }
}
