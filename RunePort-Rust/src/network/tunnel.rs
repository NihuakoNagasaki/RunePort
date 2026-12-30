use anyhow::{Result, ensure};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use std::{net::Ipv4Addr, time::Duration};
use tokio::{
    io::{self, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};
pub const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;
pub const MAX: usize = 40;

async fn bridge(mut socket: TcpStream, mut send: SendStream, mut recv: RecvStream) -> Result<()> {
    socket.set_nodelay(true)?;
    let (mut reader, mut writer) = socket.split();
    // Each FIN is independent: a server may only produce a reply after EOF.
    let upstream = async {
        io::copy(&mut reader, &mut send).await?;
        send.finish()?;
        Ok::<_, anyhow::Error>(())
    };
    let downstream = async {
        let mut buf = vec![0; 65536];
        while let Some(n) = recv.read(&mut buf).await? {
            timeout(Duration::from_secs(60), writer.write_all(&buf[..n])).await??;
        }
        writer.shutdown().await?;
        Ok::<_, anyhow::Error>(())
    };
    if let Err(e) = tokio::try_join!(upstream, downstream) {
        let _ = send.reset(1u32.into());
        let _ = recv.stop(1u32.into());
        return Err(e);
    }
    Ok(())
}

pub async fn host((send, mut recv): (SendStream, RecvStream), port: u16) -> Result<()> {
    let mut marker = [0];
    timeout(Duration::from_secs(8), recv.read_exact(&mut marker)).await??;
    ensure!(marker == [1], "Неверный маркер.");
    let socket = timeout(Duration::from_secs(5), TcpStream::connect((LOCAL, port))).await??;
    bridge(socket, send, recv).await
}
pub async fn guest(socket: TcpStream, c: Connection) -> Result<()> {
    let (mut send, recv) = timeout(Duration::from_secs(10), c.open_bi()).await??;
    send.write_all(&[1]).await?;
    bridge(socket, send, recv).await
}
