use super::{
    foundry_gate,
    password_queue::Queue,
    reconnect::{LIMIT, Retry},
    transport::{Network, close, receive, send},
    tunnel::{self, LOCAL},
};
use crate::{foundry, models::*, security::*};
use anyhow::{Context, Result, bail, ensure};
use iroh::{Endpoint, EndpointId, SecretKey, endpoint::Connection};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{Notify, Semaphore},
    task::JoinSet,
    time::{Instant, timeout, timeout_at},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zeroize::Zeroizing;

// Reuse a guest's ephemeral identity for retries only. The host enforces the
// limit using the transport identity, never the player-supplied display name.
struct FailedLogin {
    host: EndpointId,
    user: String,
    key: SecretKey,
    at: Instant,
}
static FAILED_LOGINS: Mutex<Vec<FailedLogin>> = Mutex::new(Vec::new());

fn login_key(host: EndpointId, user: &str) -> SecretKey {
    let mut list = FAILED_LOGINS.lock();
    list.retain(|last| last.at.elapsed() < Duration::from_secs(60));
    if let Some(i) = list
        .iter()
        .position(|last| last.host == host && last.user == user)
    {
        return list.remove(i).key;
    }
    SecretKey::generate()
}

#[derive(Serialize, Deserialize)]
struct Hello {
    name: String,
    token: String,
    #[serde(default)]
    resumable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    resume: Option<String>,
}
#[derive(Deserialize)]
struct Reply {
    code: String,
    info: Option<Info>,
    host: Option<String>,
    ticket: Option<String>,
}

struct Peer {
    conn: Connection,
    name: String,
    seen: Arc<Mutex<Instant>>,
}
impl Peer {
    fn new(conn: Connection, name: String) -> Self {
        let seen = Arc::new(Mutex::new(Instant::now()));
        let last = seen.clone();
        let c = conn.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(4));
            loop {
                tokio::select! {
                _=interval.tick()=>{let _=c.send_datagram(bytes::Bytes::from_static(&[0]));},
                r=c.read_datagram()=>{if r.is_err(){break} *last.lock()=Instant::now();}
                }
            }
        });
        Self { conn, name, seen }
    }
}
struct Ticket {
    bytes: Zeroizing<[u8; 24]>,
    expires: Option<Instant>,
}
#[derive(Default)]
struct State {
    peers: HashMap<String, Peer>,
    tickets: HashMap<String, Ticket>,
    retry: Option<Retry>,
    online: bool,
}
impl State {
    fn resume(&self, id: &str, value: &str) -> bool {
        self.tickets.get(id).is_some_and(|t| {
            t.expires.is_none_or(|x| x > Instant::now()) && matches(value, &t.bytes)
        })
    }
    fn prune(&mut self) {
        self.tickets
            .retain(|_, t| t.expires.is_none_or(|x| x > Instant::now()));
    }
    fn issue(&mut self, id: String) -> String {
        self.prune();
        if self.tickets.len() >= 256 {
            if let Some(old) = self
                .tickets
                .iter()
                .filter_map(|(id, t)| t.expires.map(|d| (d, id.clone())))
                .min()
            {
                self.tickets.remove(&old.1);
            }
        }
        let bytes = Zeroizing::new(token());
        let value = encode(*bytes);
        self.tickets.insert(
            id,
            Ticket {
                bytes,
                expires: None,
            },
        );
        value
    }
}
#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    stop: CancellationToken,
    reason: Arc<Mutex<String>>,
    wake: Notify,
}
impl Shared {
    fn end(&self, reason: &str) {
        *self.reason.lock() = reason.into();
        self.stop.cancel();
    }
    fn clear(&self, reason: &str) {
        let mut s = self.state.lock();
        for (_, p) in s.peers.drain() {
            close(&p.conn, reason)
        }
        s.tickets.clear();
        s.online = false;
        s.retry = None;
    }
}
pub struct Member {
    pub id: String,
    pub name: String,
    pub path: &'static str,
    pub latency: u128,
}
pub struct Snapshot {
    pub members: Vec<Member>,
    pub online: bool,
    pub retry: Option<Retry>,
}
pub struct Session {
    pub room: Room,
    pub port: u16,
    pub address: String,
    pub test_addr: Option<SocketAddr>,
    shared: Arc<Shared>,
    task: Option<tokio::task::JoinHandle<()>>,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
    }
}
impl Session {
    pub fn snapshot(&self) -> Snapshot {
        let s = self.shared.state.lock();
        let members = s
            .peers
            .iter()
            .map(|(id, p)| {
                let (path, latency) = p
                    .conn
                    .paths()
                    .iter()
                    .find(|x| x.is_selected() && p.seen.lock().elapsed() < Duration::from_secs(18))
                    .map(|x| {
                        (
                            if x.is_ip() {
                                "Напрямую"
                            } else {
                                "Через ретранслятор"
                            },
                            x.rtt().as_millis(),
                        )
                    })
                    .unwrap_or(("Проверка связи", 0));
                Member {
                    id: id.clone(),
                    name: p.name.clone(),
                    path,
                    latency,
                }
            })
            .collect();
        Snapshot {
            members,
            online: s.online,
            retry: s.retry,
        }
    }
    pub fn kick(&self, id: &str) {
        if !self.room.own() {
            return;
        }
        let mut s = self.shared.state.lock();
        s.tickets.remove(id);
        if let Some(peer) = s.peers.remove(id) {
            close(&peer.conn, "kick")
        }
    }
    pub fn retry(&self) {
        self.shared.wake.notify_one();
    }
    pub fn stop_signal(&self) -> CancellationToken {
        self.shared.stop.child_token()
    }
    pub fn ended(&self) -> bool {
        self.shared.stop.is_cancelled()
    }
    pub fn reason(&self) -> String {
        self.shared.reason.lock().clone()
    }
    pub fn stop(&self) {
        self.shared.stop.cancel();
        self.shared
            .clear(if self.room.own() { "stop" } else { "leave" });
    }
    pub async fn shutdown(mut self) {
        self.stop();
        if let Some(t) = self.task.take() {
            let _ = t.await;
        }
    }
    pub fn interrupt_local_test(&self) {
        if self.test_addr.is_some() {
            for p in self.shared.state.lock().peers.values() {
                close(&p.conn, "");
            }
        }
    }
    pub async fn host(mut room: Room, user: String, network: Network) -> Result<Self> {
        room.validate()?;
        let user = clean_name(&user)?;
        let key = SecretKey::from_bytes(&decode(
            room.private_key.as_deref().context("Это гостевое лобби.")?,
        )?);
        let (_, secret) = parse_invite(&room.invite)?;
        let info = &room.info;
        let port = info.port;
        let shared = Arc::new(Shared::default());
        let guard = shared.stop.clone().drop_guard();
        if info.kind == Kind::Foundry {
            ensure!(
                !info.secure,
                "Для защиты Setup нужен локальный HTTP Foundry. Туннель RunePort шифруется."
            );
            match foundry::probe(info).await {
                foundry::Status::Game => {}
                foundry::Status::Setup => bail!("Foundry открыт в Setup. Запустите игровой мир."),
                _ => bail!("Мир Foundry недоступен. Проверьте порт {port} и префикс пути."),
            }
        } else {
            timeout(
                Duration::from_millis(2500),
                TcpStream::connect((LOCAL, port)),
            )
            .await
            .context("Сервис не отвечает.")?
            .with_context(|| format!("Нет ответа на 127.0.0.1:{port}."))?;
        }
        let ep = network.bind(key, true).await?;
        let target = if info.kind == Kind::Foundry {
            foundry_gate::start(info.clone(), shared.stop.clone(), shared.reason.clone()).await?
        } else {
            port
        };
        let test_addr = if network.local {
            ep.bound_sockets().into_iter().find(|x| x.is_ipv4())
        } else {
            None
        };
        let address = info.url("127.0.0.1", port);
        shared.state.lock().online = network.online(&ep);
        let host = Arc::new(Host {
            user,
            secret,
            target,
            room: room.clone(),
            network,
            shared: shared.clone(),
            queue: Default::default(),
        });
        let task = tokio::spawn(host.run(ep));
        guard.disarm();
        Ok(Self {
            room,
            port,
            address,
            test_addr,
            shared,
            task: Some(task),
        })
    }
    pub async fn join(
        invite: &str,
        user: String,
        password: String,
        requested: u16,
        saved: Option<String>,
        network: Network,
    ) -> Result<Self> {
        let password = Zeroizing::new(password);
        password_len(&password)?;
        let (id, secret) = parse_invite(invite)?;
        let user = clean_name(&user)?;
        let ep = network.bind(login_key(id, &user), false).await?;
        let conn = network.connect(&ep, id).await?;
        let (info, name, ticket) = timeout(
            Duration::from_secs(78),
            authenticate(&conn, &user, &secret, &password, None),
        )
        .await
        .context("Ведущий не ответил вовремя.")?
        .inspect_err(|_| {
            close(&conn, "");
            let mut list = FAILED_LOGINS.lock();
            list.retain(|last| last.host != id || last.user != user);
            if list.len() >= 8 {
                list.remove(0);
            }
            list.push(FailedLogin {
                host: id,
                user: user.clone(),
                key: ep.secret_key().clone(),
                at: Instant::now(),
            });
        })?;
        drop(password);
        let listener = TcpListener::bind((LOCAL, requested))
            .await
            .context("Локальный порт занят. Укажите другой или оставьте поле пустым.")?;
        let port = listener.local_addr()?.port();
        let address = info.url(&format!("rp-{}.localhost", &id.to_string()[..24]), port);
        let room = Room {
            id: saved.unwrap_or_else(|| Uuid::new_v4().to_string()),
            info,
            invite: invite.trim().to_owned(),
            private_key: None,
            verifier: None,
        };
        let shared = Arc::new(Shared::default());
        let test_addr = network.test_addr;
        let guest = Guest {
            shared: shared.clone(),
            network,
            user,
            secret,
            ticket: ticket.map(Zeroizing::new),
            info: room.info.clone(),
        };
        guest.attach(&conn, name);
        let task = tokio::spawn(guest.run(ep, listener, conn));
        Ok(Self {
            room,
            port,
            address,
            test_addr,
            shared,
            task: Some(task),
        })
    }
}
struct Host {
    user: String,
    secret: [u8; 24],
    target: u16,
    room: Room,
    network: Network,
    shared: Arc<Shared>,
    queue: Queue,
}
/// Only relay discovery is degraded when a direct game survives the deadline.
struct RelayMonitor {
    initial_deadline: Instant,
    connected_once: bool,
    exhausted: bool,
}
impl RelayMonitor {
    fn new(online: bool) -> Self {
        Self {
            initial_deadline: Instant::now() + Duration::from_secs(12),
            connected_once: online,
            exhausted: false,
        }
    }

    fn should_retry(
        &mut self,
        state: &mut State,
        ready: bool,
        closed: bool,
        manual: bool,
    ) -> Result<bool> {
        state.prune();
        state.online = ready;
        if ready {
            self.connected_once = true;
            self.exhausted = false;
            state.retry = None;
            return Ok(false);
        }
        if self.exhausted {
            ensure!(
                !state.peers.is_empty() && !closed,
                "Сеть недоступна. Лобби закрыто."
            );
            return Ok(false);
        }
        if !self.connected_once && !closed && Instant::now() < self.initial_deadline {
            return Ok(false);
        }
        let retry = state.retry.get_or_insert_with(|| {
            let mut r = Retry::default();
            r.schedule();
            r
        });
        if Instant::now() >= retry.expires {
            ensure!(
                !state.peers.is_empty() && !closed,
                "Время восстановления истекло. Откройте лобби заново."
            );
            state.retry = None;
            self.exhausted = true;
            return Ok(false);
        }
        if manual || retry.next.is_some_and(|at| at <= Instant::now()) {
            retry.attempt += 1;
            retry.next = None;
            return Ok(true);
        }
        Ok(false)
    }
}
impl Host {
    async fn restore(&self, ep: &mut Endpoint) {
        if ep.is_closed() {
            if let Ok(next) = self.network.bind(ep.secret_key().clone(), true).await {
                *ep = next;
            }
        } else {
            ep.network_change().await;
        }
    }

    async fn run(self: Arc<Self>, mut ep: Endpoint) {
        let mut workers = JoinSet::new();
        let slots = Arc::new(Semaphore::new(12));
        let mut monitor = RelayMonitor::new(self.network.online(&ep));
        let mut tick = tokio::time::interval(Duration::from_millis(500));
        loop {
            let manual = tokio::select! {
                _ = self.shared.stop.cancelled() => break,
                Some(_) = workers.join_next() => continue,
                next = ep.accept(), if !ep.is_closed() => {
                    let Some(incoming) = next else { continue };
                    let Ok(permit) = slots.clone().try_acquire_owned() else {
                        incoming.refuse();
                        continue;
                    };
                    let host = self.clone();
                    workers.spawn(async move {
                        let handshake = timeout(Duration::from_secs(15), async { incoming.await });
                        if let Ok(Ok(conn)) = handshake.await {
                            host.handle(conn, permit).await;
                        }
                    });
                    continue;
                }
                _ = tick.tick() => false,
                _ = self.shared.wake.notified() => true,
            };
            let decision = monitor.should_retry(
                &mut self.shared.state.lock(),
                self.network.online(&ep),
                ep.is_closed(),
                manual,
            );
            match decision {
                Err(e) => {
                    self.shared.end(&e.to_string());
                    break;
                }
                Ok(false) => continue,
                Ok(true) => {}
            }
            tokio::select! {
                _ = self.shared.stop.cancelled() => break,
                _ = timeout(Duration::from_secs(4), self.restore(&mut ep)) => {}
            }
            if let Some(retry) = self.shared.state.lock().retry.as_mut() {
                retry.schedule();
            }
        }
        self.shared.clear("stop");
        workers.shutdown().await;
        let _ = timeout(Duration::from_millis(550), ep.close()).await;
    }
    async fn authorize(&self, c: &Connection) -> Result<Hello> {
        let mut hello: Hello = receive(c).await?;
        if !matches(&hello.token, &self.secret) {
            return reject(c, "invalid").await;
        }
        hello.name = clean_name(&hello.name)?;
        if let Some(ticket) = &hello.resume {
            if !self
                .shared
                .state
                .lock()
                .resume(&c.remote_id().to_string(), ticket)
            {
                return reject(c, "expired").await;
            }
        } else if let Some(v) = &self.room.verifier {
            send(c, serde_json::json!({"code":"password"})).await?;
            let password = Zeroizing::new(receive::<String>(c).await?);
            password_len(&password)?;
            match self.queue.check(c.remote_id(), password, v.clone()).await {
                Some(true) => {}
                Some(false) => return reject(c, "wrong").await,
                None => return reject(c, "busy").await,
            }
        }
        Ok(hello)
    }
    async fn handle(&self, c: Connection, permit: tokio::sync::OwnedSemaphorePermit) {
        let Ok(Ok(hello)) = timeout(Duration::from_secs(75), self.authorize(&c)).await else {
            close(&c, "");
            return;
        };
        let id = c.remote_id().to_string();
        let ticket = {
            let mut s = self.shared.state.lock();
            if self.shared.stop.is_cancelled()
                || c.close_reason().is_some()
                || (s.peers.contains_key(&id) && hello.resume.is_none())
                || (!s.peers.contains_key(&id) && s.peers.len() >= 24)
            {
                close(&c, "");
                return;
            }
            let ticket = if let Some(t) = hello.resume {
                if !s.resume(&id, &t) {
                    close(&c, "");
                    return;
                }
                s.tickets.get_mut(&id).unwrap().expires = None;
                Some(t)
            } else if hello.resumable {
                Some(s.issue(id.clone()))
            } else {
                s.tickets.remove(&id);
                None
            };
            if let Some(old) = s.peers.insert(id.clone(), Peer::new(c.clone(), hello.name)) {
                close(&old.conn, "")
            }
            ticket
        };
        drop(permit);
        let mut reply = serde_json::json!({"code":"ok","host":self.user,"info":self.room.info});
        if let Some(t) = ticket {
            reply["ticket"] = t.into();
        }
        if send(&c, reply).await.is_ok() {
            c.set_max_concurrent_bi_streams((tunnel::MAX as u32).into());
            let mut streams = JoinSet::new();
            loop {
                tokio::select! {
                    Some(_) = streams.join_next() => {},
                    result = c.accept_bi() => match result {
                        Ok(stream) if streams.len() < tunnel::MAX => {
                            streams.spawn(tunnel::host(stream, self.target));
                        }
                        Ok((mut tx, mut rx)) => {
                            let _ = tx.reset(1u32.into());
                            let _ = rx.stop(1u32.into());
                        }
                        Err(_) => break,
                    }
                }
            }
        }
        let mut s = self.shared.state.lock();
        if s.peers
            .get(&id)
            .is_some_and(|p| p.conn.stable_id() == c.stable_id())
        {
            s.peers.remove(&id);
            if c.close_reason()
                .is_some_and(|e| e.to_string().contains("runeport:leave"))
            {
                s.tickets.remove(&id);
            } else if let Some(ticket) = s.tickets.get_mut(&id) {
                ticket.expires = Some(Instant::now() + LIMIT);
            }
        }
        close(&c, "");
    }
}
async fn reject(c: &Connection, code: &str) -> Result<Hello> {
    send(c, serde_json::json!({"code":code})).await?;
    let _ = timeout(Duration::from_millis(2500), c.closed()).await;
    bail!("Отказ во входе.")
}

#[derive(Debug)]
struct End;
impl std::fmt::Display for End {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Ведущий завершил сеанс или отозвал доступ.")
    }
}
impl std::error::Error for End {}
async fn authenticate(
    c: &Connection,
    user: &str,
    secret: &[u8; 24],
    password: &str,
    resume: Option<&str>,
) -> Result<(Info, String, Option<String>)> {
    send(
        c,
        Hello {
            name: user.to_owned(),
            token: encode(secret),
            resumable: true,
            resume: resume.map(String::from),
        },
    )
    .await?;
    let mut reply: Reply = receive(c).await?;
    if resume.is_some() && (reply.code != "ok" || reply.ticket.as_deref() != resume) {
        return Err(End.into());
    }
    if reply.code == "password" {
        ensure!(!password.is_empty(), "Для входа нужен пароль лобби.");
        send(c, password).await?;
        reply = receive(c).await?;
    }
    match reply.code.as_str() {
        "ok" => {}
        "wrong" => bail!("Неверный пароль лобби."),
        "busy" => bail!("Слишком много попыток. Повторите через минуту."),
        _ => bail!("Ключ недействителен. Запросите новый у ведущего."),
    }
    if let Some(t) = &reply.ticket {
        decode::<24>(t)?;
    }
    let mut info = reply.info.context("Отсутствуют параметры лобби.")?;
    info.validate()?;
    Ok((
        info,
        clean_name(&reply.host.context("Не указано имя ведущего.")?)?,
        reply.ticket,
    ))
}
struct Guest {
    user: String,
    secret: [u8; 24],
    info: Info,
    network: Network,
    shared: Arc<Shared>,
    ticket: Option<Zeroizing<String>>,
}
impl Guest {
    fn attach(&self, c: &Connection, name: String) {
        let mut s = self.shared.state.lock();
        s.retry = None;
        s.online = true;
        s.peers
            .insert(c.remote_id().to_string(), Peer::new(c.clone(), name));
    }
    async fn run(self, mut ep: Endpoint, listener: TcpListener, mut c: Connection) {
        let id = c.remote_id();
        let active = async {
            loop {
                let reason = {
                    let mut streams = JoinSet::new();
                    loop {
                        tokio::select! {
                        reason=c.closed()=>break reason.to_string(),
                        Some(_)=streams.join_next()=>{},
                        result=listener.accept()=>{
                        let Ok((socket,_))=result else{self.shared.end("Ошибка локального порта.");return};
                        if streams.len()<tunnel::MAX{streams.spawn(tunnel::guest(socket,c.clone()));}
                        }
                        }
                    }
                };
                {
                    let mut s = self.shared.state.lock();
                    s.peers.clear();
                    s.online = false;
                }
                if reason.contains("runeport:kick") {
                    self.shared.end("Ведущий отключил вас от лобби.");
                    return;
                }
                if reason.contains("runeport:stop") {
                    self.shared.end("Ведущий остановил лобби.");
                    return;
                }
                let Some(ticket) = &self.ticket else {
                    self.shared.end("Соединение прервано. Войдите заново.");
                    return;
                };
                let recovery = async {
                    let mut retry = Retry::default();
                    loop {
                        retry.schedule();
                        self.shared.state.lock().retry = Some(retry);
                        if !retry.wait(&self.shared.wake).await {
                            break;
                        }
                        self.shared.state.lock().retry = Some(retry);
                        let attempt = async {
                            if ep.is_closed() {
                                ep = self.network.bind(ep.secret_key().clone(), false).await?;
                            }
                            let conn = self.network.connect(&ep, id).await?;
                            let (info, name, _) = timeout(
                                Duration::from_secs(78),
                                authenticate(&conn, &self.user, &self.secret, "", Some(ticket)),
                            )
                            .await??;
                            if info.kind != self.info.kind
                                || info.port != self.info.port
                                || info.prefix != self.info.prefix
                                || info.secure != self.info.secure
                            {
                                return Err(End.into());
                            }
                            Ok::<_, anyhow::Error>((conn, name))
                        };
                        match timeout_at(retry.expires, attempt).await {
                            Ok(Ok((conn, name))) => {
                                self.attach(&conn, name);
                                return Some(conn);
                            }
                            Ok(Err(e)) if e.is::<End>() => {
                                self.shared.end(&e.to_string());
                                return None;
                            }
                            Err(_) => break,
                            _ => {}
                        }
                    }
                    self.shared
                        .end("Время восстановления истекло. Войдите заново.");
                    None
                };
                // Reject new browser requests throughout the outage, without replaying them.
                let discard = async {
                    while let Ok((socket, _)) = listener.accept().await {
                        drop(socket)
                    }
                };
                tokio::select! {
                next=recovery=>if let Some(next)=next{c=next}else{return},
                _=discard=>{self.shared.end("Ошибка локального порта.");return}
                }
            }
        };
        tokio::select! {_=self.shared.stop.cancelled()=>{},_=active=>{}}
        drop(listener);
        self.shared.clear("leave");
        let _ = timeout(Duration::from_millis(550), ep.close()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test(start_paused = true)]
    async fn relay_grace_period_recovery_and_timeout() {
        let mut state = State::default();
        let mut monitor = RelayMonitor::new(false);
        assert!(
            !monitor
                .should_retry(&mut state, false, false, false)
                .unwrap()
        );
        assert!(state.retry.is_none());
        tokio::time::advance(Duration::from_secs(12)).await;
        assert!(
            !monitor
                .should_retry(&mut state, false, false, false)
                .unwrap()
        );
        assert!(state.retry.is_some());
        assert!(
            monitor
                .should_retry(&mut state, false, false, true)
                .unwrap()
        );
        assert!(
            !monitor
                .should_retry(&mut state, true, false, false)
                .unwrap()
        );
        assert!(state.retry.is_none());
        assert!(
            !monitor
                .should_retry(&mut state, false, false, false)
                .unwrap()
        );
        tokio::time::advance(LIMIT).await;
        assert!(
            monitor
                .should_retry(&mut state, false, false, false)
                .is_err()
        );
    }
    #[tokio::test(start_paused = true)]
    async fn tickets_bound_to_peer_and_expire() {
        let mut s = State::default();
        let a = s.issue("alice".into());
        assert!(!s.resume("bob", &a));
        assert!(s.resume("alice", &a));
        let b = s.issue("alice".into());
        assert!(!s.resume("alice", &a));
        s.tickets.get_mut("alice").unwrap().expires = Some(Instant::now() + LIMIT);
        tokio::time::advance(LIMIT).await;
        assert!(!s.resume("alice", &b));
        s.prune();
        assert!(s.tickets.is_empty());
    }
}
