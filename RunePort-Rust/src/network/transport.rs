use anyhow::{Context, Result, ensure};
use iroh::{
    Endpoint, EndpointAddr, EndpointId, RelayMode, SecretKey, Watcher,
    endpoint::{Connection, presets},
};
use serde::{Serialize, de::DeserializeOwned};
use std::{net::SocketAddr, time::Duration};
use tokio::time::timeout;

pub const ALPN: &[u8] = b"runeport/tcp/1";
#[derive(Default, Clone)]
pub struct Network {
    pub relay: String,
    pub local: bool,
    pub test_addr: Option<SocketAddr>,
}
impl Network {
    pub async fn bind(&self, key: SecretKey, host: bool) -> Result<Endpoint> {
        let mut builder = if self.local {
            Endpoint::builder(presets::Minimal)
                .bind_addr("127.0.0.1:0".parse::<SocketAddr>()?)?
                .bind_addr("[::1]:0".parse::<SocketAddr>()?)?
        } else {
            Endpoint::builder(presets::N0)
        };
        if !self.local && !self.relay.is_empty() {
            builder =
                builder.relay_mode(RelayMode::custom([self.relay.parse::<iroh::RelayUrl>()?]));
        }
        if host {
            builder = builder.alpns(vec![ALPN.to_vec()]);
        }
        Ok(builder.secret_key(key).bind().await?)
    }
    pub fn online(&self, ep: &Endpoint) -> bool {
        !ep.is_closed()
            && (self.local
                || ep
                    .home_relay_status()
                    .get()
                    .iter()
                    .any(|r| r.is_connected()))
    }
    pub async fn connect(&self, ep: &Endpoint, id: EndpointId) -> Result<Connection> {
        let mut addr = EndpointAddr::new(id);
        if self.local {
            addr = addr.with_ip_addr(self.test_addr.context("Требуется локальный адрес.")?);
        } else {
            if !self.relay.is_empty() {
                addr = addr.with_relay_url(self.relay.parse()?);
            }
            timeout(Duration::from_secs(30), ep.online())
                .await
                .context("Сеть iroh недоступна.")?;
        }
        let conn = timeout(Duration::from_secs(40), ep.connect(addr, ALPN))
            .await
            .context("Ведущий не ответил.")?
            .context("Не удалось найти лобби. Проверьте ключ и подключение к сети.")?;
        ensure!(
            conn.remote_id() == id,
            "Адрес ведущего не совпадает с ключом."
        );
        Ok(conn)
    }
}
pub async fn send(c: &Connection, value: impl Serialize) -> Result<()> {
    let data = serde_json::to_vec(&value)?;
    ensure!(data.len() <= 2048, "Слишком длинное сообщение.");
    let mut s = c.open_uni().await?;
    s.write_all(&data).await?;
    s.finish()?;
    Ok(())
}
pub async fn receive<T: DeserializeOwned>(c: &Connection) -> Result<T> {
    Ok(serde_json::from_slice(
        &c.accept_uni().await?.read_to_end(2048).await?,
    )?)
}
pub fn close(c: &Connection, reason: &str) {
    if reason.is_empty() {
        c.close(0u32.into(), b"");
    } else {
        c.close(41u32.into(), format!("runeport:{reason}").as_bytes());
    }
}
