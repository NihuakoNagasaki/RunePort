use runeport::{
    foundry::*,
    models::*,
    network::{foundry_gate::Activity, lobby::Session, password_queue::Queue, transport::Network},
    security::*,
};
use tokio::time::{Duration, advance};
fn info() -> Info {
    Info {
        name: " Тест ".into(),
        kind: Kind::Foundry,
        port: 30000,
        prefix: "world".into(),
        secure: false,
        locked: false,
    }
}
#[test]
fn management_and_ambiguous_routes() {
    for p in [
        "/setup",
        "/SeTuP/",
        "/%73etup",
        "/auth",
        "/license",
        "/api/setup",
        "/update",
        "/admin;x",
        "/shutdown",
    ] {
        assert!(management(&game_path(p, "").unwrap()), "{p}");
    }
    for p in [
        "http://localhost/setup",
        "//localhost/setup",
        "/abc/../setup",
        "/%252fsetup",
        "/%2fsetup",
        "/%5csetup",
        "/a/%",
        "/%00",
        "/a/./b",
        "/a\\setup",
    ] {
        assert!(game_path(p, "").is_none(), "{p}");
    }
    assert!(management(&game_path("/world/setup", "world").unwrap()));
    assert_eq!(
        game_path("/world/modules/test/setup.js", "world").unwrap(),
        "/modules/test/setup.js"
    );
    assert_eq!(game_path("/world/game?q=%25", "world").unwrap(), "/game");
    assert_eq!(game_path("/other/game", "world"), None);
    for route in ["join", "game", "players", "stream"] {
        let path = game_path(&format!("/world/{route}/?q=1"), "world").unwrap();
        assert!(game_page(&path));
    }
    assert!(!game_page("/modules/game"));
    assert!(!game_page("/"));
    assert!(redirect("http://example.org/world/join", &info(), true).is_none());
}
#[test]
fn explicit_game_identity() {
    assert_eq!(classify(b"<body id='join'>"), Status::Game);
    assert_eq!(
        classify(b"<title>Foundry - Setup</title><body id='join'>"),
        Status::Setup
    );
    assert_eq!(classify(b"<body class='vtt setup'>"), Status::Setup);
    assert_eq!(classify(b"Foundry Virtual Tabletop"), Status::Unknown);
}
#[test]
fn validate_invite_and_lobby() {
    let mut p = Profile::new(30000);
    let mut r = make_room(info(), None, "", false).unwrap();
    assert_eq!(r.info.name, "Тест");
    assert_eq!(r.invite.len(), 79);
    assert!(parse_invite("RP1-!").is_err());
    let invite = r.invite.clone();
    r = make_room(info(), Some(r), "", false).unwrap();
    assert_eq!(invite, r.invite);
    r.private_key = Some(identity().1);
    assert!(r.validate().is_err());
    for url in [
        "http://relay.example",
        "https://u:p@relay.example",
        "https://relay.example?q=1",
        "https://relay.example/#part",
    ] {
        p.prefs.relay = url.into();
        assert!(p.validate().is_err());
    }
    p.prefs.relay = "https://relay.example".into();
    p.validate().unwrap();
    assert!(make_room(info(), None, "12345", false).is_err());
    let mut i = info();
    i.prefix = "..".into();
    assert!(i.validate().is_err());
    i.prefix.clear();
    i.port = 0;
    assert!(i.validate().is_err());
}
#[tokio::test]
async fn password_limits_and_editor() {
    let r = make_room(info(), None, "123456", false).unwrap();
    let v = r.verifier.clone().unwrap();
    let retained = make_room(info(), Some(r), "", false).unwrap();
    assert!(retained.info.locked);
    assert!(verify("123456", retained.verifier.as_ref().unwrap()).unwrap());
    let cleared = make_room(info(), Some(retained), "", true).unwrap();
    assert!(!cleared.info.locked && cleared.verifier.is_none());
    let queue = std::sync::Arc::new(Queue::default());
    let peer = iroh::SecretKey::generate().public();
    let other = iroh::SecretKey::generate().public();
    let password = |s: &str| zeroize::Zeroizing::new(s.to_owned());
    let mut jobs = tokio::task::JoinSet::new();
    for _ in 0..8 {
        let q = queue.clone();
        let v = v.clone();
        jobs.spawn(async move { q.check(peer, password("bad"), v).await });
    }
    let mut rejected = 0;
    while let Some(result) = jobs.join_next().await {
        match result.unwrap() {
            None => rejected += 1,
            Some(ok) => assert!(!ok),
        }
    }
    assert_eq!(rejected, 2);
    assert_eq!(queue.check(peer, password("123456"), v.clone()).await, None);
    assert_eq!(
        queue.check(other, password("123456"), v.clone()).await,
        Some(true)
    );
    tokio::time::pause();
    advance(Duration::from_secs(61)).await;
    assert_eq!(queue.check(peer, password("123456"), v).await, Some(true));
}
#[tokio::test(start_paused = true)]
async fn timeout_resets_only_for_game_data() {
    let mut a = Activity::default();
    assert!(!a.update(Status::Unknown, true));
    advance(Duration::from_secs(80)).await;
    a.data();
    advance(Duration::from_secs(20)).await;
    assert!(!a.update(Status::Slow, true));
    advance(Duration::from_secs(71)).await;
    assert!(a.update(Status::Slow, true));
    assert!(!a.update(Status::Game, true));
    assert!(!a.update(Status::Offline, true));
    assert!(a.update(Status::Offline, true));
    assert!(Activity::default().update(Status::Setup, false));
}
#[tokio::test]
async fn reject_https_and_closed_port() {
    let mut i = info();
    i.secure = true;
    let room = make_room(i.clone(), None, "", false).unwrap();
    assert!(
        Session::host(
            room,
            "test".into(),
            Network {
                local: true,
                ..Default::default()
            }
        )
        .await
        .is_err()
    );
    i.secure = false;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    i.port = listener.local_addr().unwrap().port();
    drop(listener);
    assert_eq!(probe(&i).await, Status::Offline);
}
