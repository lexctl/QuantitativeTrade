use nsh_core::{prelude::*, storage::Storage};
use nsh_secure_storage::SecureStorage;
use serde::{Deserialize, Serialize};

use crate::{
    ADDRESS_KEY, DISCONNECTED, act,
    server::{Health, Server},
};

const LOGIN_KEY: &str = "server.login";

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Credentials {
    address: String,
    token: String,
}

#[derive(Clone, Copy)]
pub struct Login {
    pub connected: Signal<Option<(Server, Health)>>,
    pub address: Signal<String>,
    pub status: Signal<String>,
    pub busy: Signal<bool>,
    saved: Signal<Option<Credentials>>,
    expired: Signal<bool>,
    store: SecureStorage,
}

impl Login {
    pub fn new(store: SecureStorage) -> Self {
        Self {
            connected: signal(None),
            address: signal(Storage::get_item(ADDRESS_KEY).unwrap_or_default()),
            status: signal(String::new()),
            busy: signal(false),
            saved: signal(None),
            expired: signal(false),
            store,
        }
    }

    pub fn start(self) {
        let owner = Owner::current();
        effect(move || {
            if self.expired.get() && !self.busy.get() {
                self.expired.set(false);
                self.connected.set(None);
                let saved = self.saved.get_untracked();
                self.saved.set(None);
                owner.run(|| {
                    act(self.busy, self.status, "令牌已失效", async move {
                        if saved.is_some() && self.read().await? == saved {
                            self.store
                                .delete(LOGIN_KEY, &Default::default())
                                .await
                                .map_err(|_| "清除旧令牌失败，请输入新令牌")?;
                        }
                        Ok("访问令牌已失效，请输入新令牌".to_owned())
                    })
                });
            }
        });
        #[cfg(all(target_os = "windows", debug_assertions))]
        if std::env::args_os().any(|arg| arg == "--local") {
            match crate::local_settings() {
                Ok((address, token)) => self.submit(address, token),
                Err(message) => self.status.set(message),
            }
            return;
        }
        act(self.busy, self.status, "连接中…", async move {
            let Some(saved) = self.read().await? else {
                return Ok(DISCONNECTED.to_owned());
            };
            self.address.set(saved.address.clone());
            self.saved.set(Some(saved.clone()));
            self.verify(saved).await
        });
    }

    async fn read(self) -> Result<Option<Credentials>, String> {
        let value = self
            .store
            .read(LOGIN_KEY, &Default::default())
            .await
            .map_err(|_| "暂时无法读取安全存储，请解锁设备后重试")?;
        value
            .map(|data| {
                serde_json::from_str(&data).map_err(|_| "登录信息损坏，请重新输入令牌".to_owned())
            })
            .transpose()
    }

    pub fn has_saved_token(self) -> bool {
        self.saved.with(|saved| {
            saved.as_ref().is_some_and(|saved| {
                self.address
                    .with(|address| address.trim().trim_end_matches('/') == saved.address)
            })
        })
    }

    pub fn submit(self, address: String, token: String) {
        act(self.busy, self.status, "连接中…", async move {
            let address = address.trim().trim_end_matches('/').to_owned();
            let token = token.trim().to_owned();
            let credentials = if token.is_empty() {
                self.saved
                    .get_untracked()
                    .filter(|saved| saved.address == address)
                    .ok_or("请输入访问令牌")?
            } else {
                Credentials { address, token }
            };
            self.verify(credentials).await
        });
    }

    async fn verify(self, credentials: Credentials) -> Result<String, String> {
        let mut server = Server::new(&credentials.address, &credentials.token)?;
        let remembered = self
            .saved
            .with(|saved| saved.as_ref() == Some(&credentials));
        if remembered {
            server.expired = Some(self.expired);
        }
        let health = server.health().await?;
        server.expired = Some(self.expired);
        self.address.set(credentials.address.clone());
        if let Err(error) = Storage::set_item(ADDRESS_KEY, credentials.address.clone()) {
            log::warn!("address not saved: {error}");
        }
        if !remembered {
            let value = serde_json::to_string(&credentials).map_err(|_| "无法编码登录信息")?;
            let result = self
                .store
                .write(LOGIN_KEY, Some(&value), &Default::default())
                .await;
            self.saved.set(result.ok().map(|_| credentials));
        }
        self.connected.set(Some((server, health)));
        Ok(DISCONNECTED.to_owned())
    }
}
