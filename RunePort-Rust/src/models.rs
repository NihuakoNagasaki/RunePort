use crate::security::{clean_name, decode, parse_invite};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Foundry,
    Tcp,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct Info {
    pub name: String,
    pub kind: Kind,
    pub port: u16,
    pub secure: bool,
    pub prefix: String,
    pub locked: bool,
}
impl Info {
    pub fn validate(&mut self) -> Result<()> {
        self.name = clean_name(&self.name)?;
        ensure!(self.port > 0, "Укажите порт от 1 до 65535.");
        ensure!(
            self.prefix.len() <= 64
                && self
                    .prefix
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c)),
            "Проверьте префикс пути Foundry."
        );
        if self.kind == Kind::Tcp {
            self.secure = false;
            self.prefix.clear();
        }
        Ok(())
    }
    pub fn url(&self, host: &str, port: u16) -> String {
        if self.kind == Kind::Tcp {
            return format!("127.0.0.1:{port}");
        }
        let proto = if self.secure { "https" } else { "http" };
        let mut url = format!("{proto}://{host}:{port}/");
        if !self.prefix.is_empty() {
            url.push_str(&self.prefix);
            url.push('/');
        }
        url
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Verifier {
    pub salt: String,
    pub digest: String,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Room {
    pub id: String,
    pub info: Info,
    pub invite: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub private_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verifier: Option<Verifier>,
}
impl Room {
    pub fn own(&self) -> bool {
        self.private_key.is_some()
    }
    pub fn validate(&mut self) -> Result<()> {
        self.info.validate()?;
        let (peer, _) = parse_invite(&self.invite)?;
        ensure!(!self.id.is_empty(), "Отсутствует ID лобби.");
        if let Some(key) = &self.private_key {
            ensure!(
                iroh::SecretKey::from_bytes(&decode(key)?).public() == peer,
                "Профиль лобби повреждён."
            );
            ensure!(
                self.info.locked == self.verifier.is_some(),
                "Неверная защита лобби."
            );
        } else {
            ensure!(self.verifier.is_none(), "Недопустимый профиль гостя.")
        }
        if let Some(v) = &self.verifier {
            decode::<16>(&v.salt)?;
            decode::<32>(&v.digest)?;
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Prefs {
    pub user: String,
    pub foundry_port: u16,
    pub relay: String,
    pub tray: bool,
}
impl Prefs {
    pub fn validate(&mut self) -> Result<()> {
        self.user = clean_name(&self.user)?;
        ensure!(self.foundry_port > 0, "Проверьте порт Foundry.");
        self.relay = self.relay.trim().into();
        if !self.relay.is_empty() {
            ensure!(
                self.relay.len() < 512
                    && url::Url::parse(&self.relay).is_ok_and(|u| u.scheme() == "https"
                        && u.host().is_some()
                        && u.username().is_empty()
                        && u.password().is_none()
                        && u.query().is_none()
                        && u.fragment().is_none()),
                "Укажите HTTPS-адрес ретранслятора без пароля и параметров."
            );
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Profile {
    pub prefs: Prefs,
    pub rooms: Vec<Room>,
}
impl Profile {
    pub fn new(port: u16) -> Self {
        use rand::Rng;
        Self {
            prefs: Prefs {
                user: format!("Игрок {}", rand::thread_rng().gen_range(100..1000)),
                foundry_port: port,
                relay: String::new(),
                tray: true,
            },
            rooms: Vec::new(),
        }
    }
    pub fn validate(&mut self) -> Result<()> {
        self.prefs.validate()?;
        let mut ids = std::collections::HashSet::new();
        for room in &mut self.rooms {
            room.validate()?;
            ensure!(ids.insert(room.id.clone()), "Дублирующийся ID лобби.");
        }
        Ok(())
    }
    pub fn put(&mut self, room: Room) {
        self.rooms.retain(|r| r.id != room.id);
        self.rooms.insert(0, room);
    }
}
