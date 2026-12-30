//! Optional cross-version tests use the already built original, never its user data.
use runeport::{
    models::*,
    network::{lobby::Session, transport::Network, tunnel::LOCAL},
    security::make_room,
};
use std::process::Stdio;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    process::Command,
    time::{Duration, timeout},
};

const JS: &str = r#"
const {Lobby}=require('../out/src/main/network/lobby.js');
const {makeRoom}=require('../out/src/main/security.js');
const TCP=require('node:net');
const [role,port,addr,invite]=process.argv.slice(1);
const l=new Lobby('Electron 1.2',{localTest:true,testAddress:addr},()=>{});
setTimeout(()=>process.exit(2),20000);
(async()=>{
 if(role==='host'){
 const r=await makeRoom({name:'Original',kind:'tcp',port:+port,secure:false,prefix:'',password:'секрет'});
 await l.host(r);
 console.log(JSON.stringify([l.addressForTest,r.invite]));
 process.stdin.once('data',async()=>{await l.close();process.exit(0)});
 }else{
 await l.join(invite,'секрет',0);
 const s=TCP.createConnection(l.state().localPort,'127.0.0.1',()=>s.end('from node'));
 let data='';s.on('data',b=>data+=b);
 s.on('end',async()=>{if(data!=='from node')process.exit(3);await l.close();process.exit(0)});
 }
})().catch(e=>{console.error(e);process.exit(1)});
"#;

async fn server() -> u16 {
    let listener = TcpListener::bind((LOCAL, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = Vec::new();
                socket.read_to_end(&mut buf).await.unwrap();
                socket.write_all(&buf).await.unwrap();
            });
        }
    });
    port
}
#[tokio::test]
#[ignore = "Requires original Node build"]
async fn original_guest_rust_host() {
    let port = server().await;
    let room = make_room(
        Info {
            kind: Kind::Tcp,
            name: "Rust".into(),
            port,
            prefix: String::new(),
            secure: false,
            locked: false,
        },
        None,
        "секрет",
        false,
    )
    .unwrap();
    let host = Session::host(
        room,
        "Rust".into(),
        Network {
            local: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let status = Command::new("node")
        .args([
            "-e",
            JS,
            "guest",
            "0",
            &host.test_addr.unwrap().to_string(),
            &host.room.invite,
        ])
        .kill_on_drop(true)
        .status()
        .await
        .unwrap();
    assert!(status.success(), "{status}");
    host.shutdown().await
}
#[tokio::test]
#[ignore = "Requires original Node build"]
async fn rust_guest_original_host() {
    let port = server().await;
    let mut node = Command::new("node")
        .args(["-e", JS, "host", &port.to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let line = BufReader::new(node.stdout.take().unwrap())
        .lines()
        .next_line()
        .await
        .unwrap()
        .unwrap();
    let (addr, invite): (String, String) = serde_json::from_str(&line).unwrap();
    let guest = Session::join(
        &invite,
        "Rust".into(),
        "секрет".into(),
        0,
        None,
        Network {
            local: true,
            test_addr: Some(addr.parse().unwrap()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    timeout(Duration::from_secs(8), async {
        let mut socket = TcpStream::connect((LOCAL, guest.port)).await.unwrap();
        socket.write_all(b"from rust").await.unwrap();
        socket.shutdown().await.unwrap();
        let mut reply = String::new();
        socket.read_to_string(&mut reply).await.unwrap();
        assert_eq!(reply, "from rust");
    })
    .await
    .unwrap();
    guest.shutdown().await;
    node.stdin.take().unwrap().write_all(b"done").await.unwrap();
    assert!(node.wait().await.unwrap().success());
}

#[test]
#[ignore = "Requires original Electron runtime"]
fn import_encrypted_fixture() {
    use runeport::{security::verify, storage};
    use std::{fs, path::Path};
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let exe = root
        .join("../node_modules/electron/dist/electron.exe")
        .canonicalize()
        .unwrap();
    let dir = root.join(".cache").join(uuid::Uuid::new_v4().to_string());
    let src = dir.join("old");
    let dst = dir.join("new");
    fs::create_dir_all(&src).unwrap();
    let helper = dir.join("write.cjs");
    fs::write(
        &helper,
        r#"
const {app,safeStorage}=require('electron'),fs=require('node:fs'),path=require('node:path');
app.setName('RunePort');
app.disableHardwareAcceleration();
app.whenReady().then(async()=>{
 const {makeRoom}=require(path.resolve('../out/src/main/security.js'));
 const r=await makeRoom({name:'Demo',kind:'tcp',port:30000,prefix:'',password:'секрет'});
 const profile={rooms:[r],prefs:{user:'Demo',foundryPort:40000,tray:true,relay:''}};
 const blob=await safeStorage.encryptStringAsync(JSON.stringify(profile));
 fs.writeFileSync(path.join(app.getPath('userData'),'profile.dat'),blob);
 app.quit();
}).catch(e=>{console.error(e);app.exit(1)});
"#,
    )
    .unwrap();
    let status = std::process::Command::new(&exe)
        .arg(&helper)
        .arg(format!("--user-data-dir={}", src.display()))
        .status()
        .unwrap();
    assert!(status.success());
    let before = fs::read(src.join("profile.dat")).unwrap();
    assert_eq!(storage::import_electron(&exe, &src, &dst).unwrap(), 1);
    assert_eq!(storage::import_electron(&exe, &src, &dst).unwrap(), 0);
    let p = storage::load(&dst, 30000).unwrap();
    assert_eq!(p.prefs.foundry_port, 40000);
    assert!(verify("секрет", p.rooms[0].verifier.as_ref().unwrap()).unwrap());
    assert_eq!(before, fs::read(src.join("profile.dat")).unwrap());
}
