use runeport::{
    models::*,
    network::{lobby::Session, transport::Network, tunnel::LOCAL},
    security::*,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::{Duration, sleep, timeout},
};

fn local() -> Network {
    Network {
        local: true,
        ..Default::default()
    }
}
fn client(host: &Session) -> Network {
    Network {
        test_addr: host.test_addr,
        ..local()
    }
}
fn room(port: u16, kind: Kind, password: &str) -> Room {
    make_room(
        Info {
            kind,
            port,
            name: "Тест".into(),
            locked: false,
            prefix: String::new(),
            secure: false,
        },
        None,
        password,
        false,
    )
    .unwrap()
}
async fn join(host: &Session, pass: &str) -> anyhow::Result<Session> {
    Session::join(
        &host.room.invite,
        "Гость".into(),
        pass.into(),
        0,
        None,
        client(host),
    )
    .await
}
async fn until(f: impl Fn() -> bool) {
    timeout(Duration::from_secs(8), async {
        while !f() {
            sleep(Duration::from_millis(25)).await
        }
    })
    .await
    .unwrap()
}
async fn exchange(port: u16, data: &[u8]) -> Vec<u8> {
    timeout(Duration::from_secs(10), async {
        let mut s = TcpStream::connect((LOCAL, port)).await.unwrap();
        s.write_all(data).await.unwrap();
        s.shutdown().await.unwrap();
        let mut out = Vec::new();
        s.read_to_end(&mut out).await.unwrap();
        out
    })
    .await
    .unwrap()
}
async fn echo() -> u16 {
    let server = TcpListener::bind((LOCAL, 0)).await.unwrap();
    let port = server.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut c, _)) = server.accept().await {
            tokio::spawn(async move {
                let mut data = Vec::new();
                let _ = c.read_to_end(&mut data).await;
                let _ = c.write_all(&data).await;
            });
        }
    });
    port
}
#[tokio::test]
async fn password_lockout_is_local_to_one_guest() {
    let host = Session::host(
        room(echo().await, Kind::Tcp, "secret"),
        "Host".into(),
        local(),
    )
    .await
    .unwrap();
    for _ in 0..6 {
        let error = join(&host, "wrong").await.err().unwrap();
        assert!(error.to_string().contains("Неверный пароль"), "{error}");
    }
    let error = join(&host, "secret").await.err().unwrap();
    assert!(
        error.to_string().contains("Слишком много попыток"),
        "{error}"
    );
    let guest = Session::join(
        &host.room.invite,
        "Other".into(),
        "secret".into(),
        0,
        None,
        client(&host),
    )
    .await
    .unwrap();
    assert_eq!(
        exchange(guest.port, b"still available").await,
        b"still available"
    );
    guest.shutdown().await;
    host.shutdown().await;
}

#[tokio::test]
async fn reverse_fin_and_port_conflict() {
    let server = TcpListener::bind((LOCAL, 0)).await.unwrap();
    let port = server.local_addr().unwrap().port();
    let host = Session::host(room(port, Kind::Tcp, ""), "Host".into(), local())
        .await
        .unwrap();
    server.accept().await.unwrap();
    assert!(
        Session::join(
            &host.room.invite,
            "Busy".into(),
            "".into(),
            port,
            None,
            client(&host)
        )
        .await
        .is_err()
    );
    let guest = join(&host, "").await.unwrap();
    let mut c = TcpStream::connect((LOCAL, guest.port)).await.unwrap();
    timeout(Duration::from_secs(8), async {
        let (mut upstream, _) = server.accept().await.unwrap();
        upstream.write_all(b"hello").await.unwrap();
        upstream.shutdown().await.unwrap();
        let mut data = Vec::new();
        c.read_to_end(&mut data).await.unwrap();
        assert_eq!(data, b"hello");
        c.write_all(b"response").await.unwrap();
        c.shutdown().await.unwrap();
        data.clear();
        upstream.read_to_end(&mut data).await.unwrap();
        assert_eq!(data, b"response");
    })
    .await
    .unwrap();
    guest.shutdown().await;
    host.shutdown().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn credentials_rejoin_same_port_and_kick() {
    let port = echo().await;
    let host = Session::host(room(port, Kind::Tcp, "пароль"), "Ведущий".into(), local())
        .await
        .unwrap();
    let mut bad = host.room.invite.clone();
    bad.replace_range(52..54, if &bad[52..54] == "AA" { "BB" } else { "AA" });
    let e = Session::join(&bad, "А".into(), "".into(), 0, None, client(&host))
        .await
        .err()
        .unwrap();
    assert!(e.to_string().contains("Ключ"), "{e}");
    for pass in ["", "ошибка"] {
        assert!(
            join(&host, pass)
                .await
                .err()
                .unwrap()
                .to_string()
                .contains("пароль")
        )
    }
    assert!(host.snapshot().members.is_empty());
    let (g1, g2) = tokio::join!(join(&host, "пароль"), join(&host, "пароль"));
    let guest = g1.unwrap();
    let other = g2.unwrap();
    assert_eq!(host.snapshot().members.len(), 2);
    other.shutdown().await;
    until(|| host.snapshot().members.len() == 1).await;
    let id = host.snapshot().members[0].id.clone();
    let data = vec![42u8; 3 * 1024 * 1024];
    assert_eq!(exchange(guest.port, &data).await.len(), data.len());
    host.interrupt_local_test();
    until(|| guest.snapshot().retry.is_some()).await;
    assert!(TcpListener::bind((LOCAL, guest.port)).await.is_err());
    guest.retry();
    until(|| guest.snapshot().online).await;
    assert_eq!(host.snapshot().members[0].id, id);
    assert_eq!(exchange(guest.port, b"after").await, b"after");
    host.kick(&id);
    until(|| guest.ended()).await;
    assert!(guest.reason().contains("отключил"), "{}", guest.reason());
    guest.shutdown().await;
    host.shutdown().await;
}
async fn http(port: u16, path: &str) -> String {
    timeout(Duration::from_secs(8), async {
        let mut socket = TcpStream::connect((LOCAL, port)).await.unwrap();
        socket
            .write_all(
                format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            )
            .await
            .unwrap();
        let mut response = String::new();
        socket.read_to_string(&mut response).await.unwrap();
        response
    })
    .await
    .unwrap()
}
#[tokio::test]
async fn foundry_http_upgrade_and_setup() {
    let server = TcpListener::bind((LOCAL, 0)).await.unwrap();
    let port = server.local_addr().unwrap().port();
    let setup = Arc::new(AtomicBool::new(false));
    let change = setup.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = server.accept().await {
            let setup = change.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                while !buf.ends_with(b"\r\n\r\n") {
                    let Ok(byte) = socket.read_u8().await else {
                        return;
                    };
                    buf.push(byte);
                }
                let request = String::from_utf8_lossy(&buf);
                if request.contains("GET /socket.io/") {
                    socket.write_all(b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n").await.unwrap();
                    let mut frame = [0; 8];
                    socket.read_exact(&mut frame).await.unwrap();
                    assert_eq!(&frame, &[129, 130, 1, 2, 3, 4, 105, 107]);
                    socket.write_all(&[129, 2, 104, 105]).await.unwrap();
                    let _ = socket.read_u8().await;
                    return;
                }
                let body = if setup.load(Ordering::SeqCst) || request.contains("GET /join ") {
                    "<body id='setup'>PRIVATE".to_owned()
                } else if request.contains("GET /players/") {
                    format!(
                        "<body id='players'>{}<form id='setup'>PRIVATE",
                        " ".repeat(80_000)
                    )
                } else if request.contains("GET /stream ") {
                    "<body id='setup'>PRIVATE".to_owned()
                } else if request.contains("GET /game?large") {
                    format!(
                        "<body id='game'>PRIVATE{}",
                        "x".repeat(runeport::foundry::MAX_PAGE_BYTES)
                    )
                } else if request.contains("GET /game?unknown") {
                    "<body>PRIVATE".to_owned()
                } else if request.contains("GET /game?long") {
                    format!("<body id='game'>{}END", "x".repeat(90_000))
                } else if request.contains("GET /modules/file.html") {
                    format!("{}END", "x".repeat(runeport::foundry::MAX_PAGE_BYTES))
                } else {
                    "<body data-view='game'>world".to_owned()
                };
                let _=socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await;
            });
        }
    });
    let r = room(port, Kind::Foundry, "");
    let host = Session::host(r.clone(), "Host".into(), local())
        .await
        .unwrap();
    let g = join(&host, "").await.unwrap();
    assert!(g.address.contains(".localhost:"));
    assert!(http(g.port, "/").await.contains("world"));
    assert!(http(g.port, "/game?long").await.ends_with("END"));
    assert!(http(g.port, "/modules/file.html").await.ends_with("END"));
    for path in [
        "/setup",
        "/%73etup",
        "/auth",
        "/license",
        "/api/setup",
        "/join",
        "/players/?test",
        "/stream",
        "/game?large",
        "/game?unknown",
    ] {
        let reply = http(g.port, path).await;
        assert!(
            reply.starts_with("HTTP/1.1 403") && !reply.contains("PRIVATE"),
            "{reply}"
        );
    }
    timeout(Duration::from_secs(10),async{
 let mut socket=TcpStream::connect((LOCAL,g.port)).await.unwrap();
 socket.write_all(b"GET /socket.io/ HTTP/1.1\r\nHost: localhost\r\nConnection: upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n").await.unwrap();
 let mut response=Vec::new();while !response.ends_with(b"\r\n\r\n"){response.push(socket.read_u8().await.unwrap())}
 assert!(response.starts_with(b"HTTP/1.1 101"),"{}",String::from_utf8_lossy(&response));
 socket.write_all(&[129,130,1,2,3,4,105,107]).await.unwrap();
 let mut frame=[0;4];socket.read_exact(&mut frame).await.unwrap();assert_eq!(frame,[129,2,104,105]);
 setup.store(true,Ordering::SeqCst);until(||host.ended()&&g.ended()).await;
 assert!(socket.read_u8().await.is_err());
 }).await.unwrap();
    assert!(host.reason().contains("Setup"));
    assert!(Session::host(r, "Host".into(), local()).await.is_err());
    g.shutdown().await;
    host.shutdown().await;
}
#[tokio::test]
async fn cancel_during_recovery_releases_listener() {
    let host = Session::host(room(echo().await, Kind::Tcp, ""), "Host".into(), local())
        .await
        .unwrap();
    let guest = join(&host, "").await.unwrap();
    let port = guest.port;
    host.interrupt_local_test();
    until(|| guest.snapshot().retry.is_some()).await;
    guest.shutdown().await;
    assert!(TcpListener::bind((LOCAL, port)).await.is_ok());
    host.shutdown().await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "Uses public iroh discovery and relays with ephemeral test endpoints"]
async fn public_discovery_and_tcp() {
    let host = Session::host(
        room(echo().await, Kind::Tcp, ""),
        "Test".into(),
        Network::default(),
    )
    .await
    .unwrap();
    timeout(Duration::from_secs(40), async {
        while !host.snapshot().online {
            sleep(Duration::from_millis(250)).await
        }
    })
    .await
    .expect("iroh relay unavailable");
    let guest = Session::join(
        &host.room.invite,
        "Test guest".into(),
        String::new(),
        0,
        None,
        Network::default(),
    )
    .await
    .unwrap();
    assert_eq!(
        exchange(guest.port, b"RunePort test").await,
        b"RunePort test"
    );
    println!("Transport: {}", guest.snapshot().members[0].path);
    guest.shutdown().await;
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn six_concurrent_correct_password_players() {
    let password = "test password 123";
    let host = Session::host(
        room(echo().await, Kind::Tcp, password),
        "Host".into(),
        local(),
    )
    .await
    .unwrap();
    let (a, b, c, d, e, f) = tokio::join!(
        join(&host, password),
        join(&host, password),
        join(&host, password),
        join(&host, password),
        join(&host, password),
        join(&host, password)
    );
    let guests = [
        a.unwrap(),
        b.unwrap(),
        c.unwrap(),
        d.unwrap(),
        e.unwrap(),
        f.unwrap(),
    ];
    assert_eq!(host.snapshot().members.len(), 6);
    for guest in guests {
        assert_eq!(exchange(guest.port, b"queue test").await, b"queue test");
        guest.shutdown().await;
    }
    host.shutdown().await;
}
