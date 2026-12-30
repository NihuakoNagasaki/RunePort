use crate::{
    foundry::Config,
    models::*,
    network::{lobby::Session, transport::Network},
    security, storage,
};
use anyhow::{Context, Result, ensure};
use std::path::PathBuf;
use tokio::{runtime::Runtime, sync::oneshot};
use zeroize::Zeroizing;
pub enum Start {
    Host(Info, Option<Room>, Zeroizing<String>, bool),
    Resume(Room),
    Join(String, Zeroizing<String>, u16),
}
pub struct Work {
    pub label: &'static str,
    reply: oneshot::Receiver<Result<Session>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Work {
    fn drop(&mut self) {
        self.task.abort();
    }
}
pub struct App {
    pub profile: Profile,
    pub config: Config,
    pub session: Option<Session>,
    pub work: Option<Work>,
    dir: PathBuf,
    runtime: Runtime,
}
impl App {
    pub fn load(dir: PathBuf) -> Result<Self> {
        let config = Config::read();
        let profile = storage::load(&dir, config.port)?;
        Ok(Self {
            profile,
            config,
            dir,
            session: None,
            work: None,
            runtime: Runtime::new()?,
        })
    }
    pub fn save(&mut self, mut p: Profile) -> Result<()> {
        p.validate()?;
        storage::save(&self.dir, &p)?;
        self.profile = p;
        Ok(())
    }
    pub fn change_room(&mut self, id: &str, rotate: bool) -> Result<()> {
        ensure!(
            !self.session.as_ref().is_some_and(|s| s.room.id == id),
            "Завершите сеанс."
        );
        let mut p = self.profile.clone();
        if rotate {
            let room = p
                .rooms
                .iter_mut()
                .find(|r| r.id == id && r.own())
                .context("Лобби не найдено.")?;
            let (invite, key) = security::identity();
            room.invite = invite;
            room.private_key = Some(key);
        } else {
            p.rooms.retain(|r| r.id != id);
        }
        self.save(p)
    }
    pub fn start(&mut self, action: Start) -> Result<()> {
        ensure!(
            self.session.is_none() && self.work.is_none(),
            "Сначала завершите текущий сеанс."
        );
        let prefs = self.profile.prefs.clone();
        let network = Network {
            relay: prefs.relay,
            ..Default::default()
        };
        let saved = if let Start::Join(invite, _, _) = &action {
            let found = self
                .profile
                .rooms
                .iter()
                .find(|r| r.invite == invite.trim());
            ensure!(
                !found.is_some_and(Room::own),
                "Это ваше лобби. Запустите его в разделе «Мои лобби»."
            );
            found.map(|r| r.id.clone())
        } else {
            None
        };
        let label = if matches!(action, Start::Join(..)) {
            "Подключение к ведущему…"
        } else {
            "Запуск лобби…"
        };
        let (send, reply) = oneshot::channel();
        let task = self.runtime.spawn(async move {
            let future = async {
                let room = match action {
                    Start::Join(invite, pass, port) => {
                        return Session::join(
                            &invite,
                            prefs.user,
                            pass.to_string(),
                            port,
                            saved,
                            network,
                        )
                        .await;
                    }
                    Start::Resume(r) => r,
                    Start::Host(info, old, pass, clear) => {
                        tokio::task::spawn_blocking(move || {
                            security::make_room(info, old, &pass, clear)
                        })
                        .await??
                    }
                };
                Session::host(room, prefs.user, network).await
            };
            let _ = send.send(future.await);
        });
        self.work = Some(Work { label, task, reply });
        Ok(())
    }
    pub fn poll(&mut self) -> Result<bool> {
        let Some(w) = &mut self.work else {
            return Ok(false);
        };
        let result = match w.reply.try_recv() {
            Err(oneshot::error::TryRecvError::Empty) => return Ok(false),
            Err(_) => Err(anyhow::anyhow!("Операция прервана.")),
            Ok(r) => r,
        };
        self.work = None;
        let session = result?;
        let mut p = self.profile.clone();
        p.put(session.room.clone());
        self.save(p)?;
        self.session = Some(session);
        Ok(true)
    }
    pub fn stop(&mut self) {
        self.work = None;
        if let Some(session) = self.session.take() {
            session.stop();
            self.runtime.spawn(session.shutdown());
        }
    }
}
impl Drop for App {
    fn drop(&mut self) {
        self.work = None;
        if let Some(session) = self.session.take() {
            self.runtime.block_on(session.shutdown());
        }
    }
}
