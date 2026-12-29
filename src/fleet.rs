use crate::config::Config;
use crate::db::{ClientDocRef, FileRecord, MetaDb};
use crate::utils::parse_bot_user_id;
use auragram::storage::{SharedStorage, StorageAccount};
use auragram::{
    Client, ClientParams, DocumentRefresh, DownloadSource, StoredSession, get_channel_document,
    types,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::{error, info, warn};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub struct FleetClient {
    pub index: usize,
    pub label: String,
    pub user_id: u64,
    pub username: String,
    pub is_bot: bool,
    pub client: Arc<Client>,
    pub active_streams: AtomicUsize,
    pub consecutive_errors: AtomicUsize,
    pub cooldown_until_ms: AtomicU64,
}

impl FleetClient {
    pub fn is_healthy(&self, ts_ms: u64) -> bool {
        ts_ms >= self.cooldown_until_ms.load(Ordering::Relaxed)
    }

    pub fn record_success(&self) {
        self.consecutive_errors.store(0, Ordering::Relaxed);
    }

    pub fn record_error(&self, is_flood_wait: bool) {
        let errs = self.consecutive_errors.fetch_add(1, Ordering::Relaxed) + 1;
        if is_flood_wait || errs >= 3 {
            let cooldown_ms = if is_flood_wait { 30_000 } else { 15_000 };
            self.cooldown_until_ms
                .store(now_ms().saturating_add(cooldown_ms), Ordering::Relaxed);
            warn!(
                label = %self.label,
                username = %self.username,
                errs,
                cooldown_s = cooldown_ms / 1000,
                "fleet client entered cooldown"
            );
        }
    }
}

pub struct ClientLease {
    pub client: Arc<FleetClient>,
}

impl Drop for ClientLease {
    fn drop(&mut self) {
        self.client.active_streams.fetch_sub(1, Ordering::Relaxed);
    }
}

pub struct Fleet {
    pub primary: Arc<FleetClient>,
    pub clients: Vec<Arc<FleetClient>>,
    rr_cursor: AtomicUsize,
}

impl Fleet {
    pub async fn init(cfg: &Config) -> Result<Arc<Self>, String> {
        std::fs::create_dir_all(&cfg.data_dir)
            .map_err(|e| format!("failed to create DATA_DIR {}: {e}", cfg.data_dir.display()))?;
        let fleet_db_path = cfg.data_dir.join("fleet.redb");
        let shared = SharedStorage::open(&fleet_db_path)
            .map_err(|e| format!("failed to open SharedStorage {}: {e}", fleet_db_path.display()))?;

        let primary_bot_id = parse_bot_user_id(&cfg.bot_token)
            .ok_or_else(|| "BOT_TOKEN does not start with numeric bot user ID".to_string())?;
        let primary_storage = shared.account(StorageAccount {
            user_id: primary_bot_id,
            is_bot: true,
            test_mode: false,
        });
        let primary_client = Client::connect_bot_cached(
            primary_storage,
            cfg.api_id,
            cfg.api_hash.clone(),
            cfg.bot_token.clone(),
            cfg.dc_id,
            ClientParams::default(),
        )
        .await
        .map_err(|e| format!("primary bot connect failed: {e}"))?;

        let primary_me = primary_client
            .me()
            .await
            .map_err(|e| format!("primary get_me failed: {e}"))?;
        let primary_info = auragram::UserInfo::from(&primary_me);
        let primary_username = primary_info
            .username
            .clone()
            .unwrap_or_else(|| format!("bot_{}", primary_info.id));

        let primary = Arc::new(FleetClient {
            index: 0,
            label: "bot1".to_string(),
            user_id: primary_info.id as u64,
            username: primary_username.clone(),
            is_bot: true,
            client: primary_client,
            active_streams: AtomicUsize::new(0),
            consecutive_errors: AtomicUsize::new(0),
            cooldown_until_ms: AtomicU64::new(0),
        });
        info!(
            label = %primary.label,
            user_id = primary.user_id,
            username = %primary.username,
            "connected primary bot"
        );

        // Always retain the primary bot (index 0) inside the streaming pool.
        let mut clients = vec![primary.clone()];

        for (offset, entry) in cfg.multi_tokens.iter().enumerate() {
            let idx = offset + 1;
            let label = format!("client{}", idx + 1);
            if entry.is_session_string() {
                match StoredSession::parse(&entry.value) {
                    Ok(session) => {
                        let storage = shared.account(StorageAccount {
                            user_id: session.user_id,
                            is_bot: session.is_bot,
                            test_mode: session.test_mode,
                        });
                        match Client::connect(storage, session, ClientParams::default()).await {
                            Ok(client) => match client.me().await {
                                Ok(me) => {
                                    let info = auragram::UserInfo::from(&me);
                                    let fc = Arc::new(FleetClient {
                                        index: idx,
                                        label: label.clone(),
                                        user_id: info.id as u64,
                                        username: info
                                            .username
                                            .clone()
                                            .unwrap_or_else(|| format!("user_{}", info.id)),
                                        is_bot: info.is_bot,
                                        client,
                                        active_streams: AtomicUsize::new(0),
                                        consecutive_errors: AtomicUsize::new(0),
                                        cooldown_until_ms: AtomicU64::new(0),
                                    });
                                    info!(name = %entry.name, label = %label, user_id = fc.user_id, "connected multi-client session");
                                    clients.push(fc);
                                }
                                Err(e) => error!(name = %entry.name, error = %e, "multi-client get_me failed"),
                            },
                            Err(e) => error!(name = %entry.name, error = %e, "multi-client session connect failed"),
                        }
                    }
                    Err(e) => error!(name = %entry.name, error = %e, "invalid MULTI_TOKEN session string"),
                }
            } else {
                let Some(bot_id) = parse_bot_user_id(&entry.value) else {
                    warn!(name = %entry.name, "skipping MULTI_TOKEN without numeric bot ID prefix");
                    continue;
                };
                let storage = shared.account(StorageAccount {
                    user_id: bot_id,
                    is_bot: true,
                    test_mode: false,
                });
                match tokio::time::timeout(
                    std::time::Duration::from_secs(20),
                    Client::connect_bot_cached(
                        storage,
                        cfg.api_id,
                        cfg.api_hash.clone(),
                        entry.value.clone(),
                        cfg.dc_id,
                        ClientParams::default(),
                    ),
                )
                .await
                {
                    Ok(Ok(client)) => match tokio::time::timeout(
                        std::time::Duration::from_secs(10),
                        client.me(),
                    )
                    .await
                    {
                        Ok(Ok(me)) => {
                            let info = auragram::UserInfo::from(&me);
                            let fc = Arc::new(FleetClient {
                                index: idx,
                                label: label.clone(),
                                user_id: info.id as u64,
                                username: info
                                    .username
                                    .clone()
                                    .unwrap_or_else(|| format!("bot_{}", info.id)),
                                is_bot: true,
                                client,
                                active_streams: AtomicUsize::new(0),
                                consecutive_errors: AtomicUsize::new(0),
                                cooldown_until_ms: AtomicU64::new(0),
                            });
                            info!(name = %entry.name, label = %label, user_id = fc.user_id, username = %fc.username, "connected multi-client bot");
                            clients.push(fc);
                        }
                        Ok(Err(e)) => error!(name = %entry.name, error = %e, "multi-bot get_me failed"),
                        Err(_) => error!(name = %entry.name, "multi-bot get_me timed out (10s)"),
                    },
                    Ok(Err(e)) => error!(name = %entry.name, error = %e, "multi-bot connect failed"),
                    Err(_) => error!(name = %entry.name, "multi-bot connect timed out (20s); skipping"),
                }
            }
        }

        Ok(Arc::new(Self {
            primary,
            clients,
            rr_cursor: AtomicUsize::new(0),
        }))
    }

    /// Fair least-loaded selection with round-robin tie breaking, preferring healthy clients.
    pub fn pick_client(&self) -> ClientLease {
        let len = self.clients.len();
        let start = self.rr_cursor.fetch_add(1, Ordering::Relaxed) % len;
        let ts = now_ms();
        let mut best: Option<&Arc<FleetClient>> = None;
        let mut best_load = usize::MAX;
        for pass in 0..2 {
            for step in 0..len {
                let candidate = &self.clients[(start + step) % len];
                if pass == 0 && !candidate.is_healthy(ts) {
                    continue;
                }
                let load = candidate.active_streams.load(Ordering::Relaxed);
                if load < best_load {
                    best = Some(candidate);
                    best_load = load;
                }
            }
            if best.is_some() {
                break;
            }
        }
        let chosen = best.unwrap_or(&self.clients[start]);
        chosen.active_streams.fetch_add(1, Ordering::Relaxed);
        ClientLease {
            client: chosen.clone(),
        }
    }

    pub fn loads_snapshot(&self) -> Vec<(String, usize)> {
        let ts = now_ms();
        self.clients
            .iter()
            .map(|c| {
                let kind = if c.is_bot { "bot" } else { "user" };
                let suffix = if c.is_healthy(ts) { "" } else { ", cooldown" };
                (
                    format!("{} @{} ({kind}{suffix})", c.label, c.username),
                    c.active_streams.load(Ordering::Relaxed),
                )
            })
            .collect()
    }

    /// Pre-warm channel document references across all fleet accounts right after upload
    /// so the very first download immediately stripes across every reachable bot.
    pub async fn prewarm_file_refs(&self, db: &MetaDb, record: &FileRecord) {
        if record.flog_chat_id >= -1_000_000_000_000 || self.clients.len() <= 1 {
            return;
        }
        let tasks = self.clients.iter().filter_map(|fc| {
            if record.client_refs.contains_key(&fc.user_id) {
                return None;
            }
            let fc = fc.clone();
            let db = db.clone();
            let rec_id = record.id.clone();
            let flog_chat_id = record.flog_chat_id;
            let msg_id = record.flog_message_id;
            Some(async move {
                let peer = fc.client.resolve_peer_ref(flog_chat_id).await.ok()?;
                let ch = match peer {
                    types::InputPeer::InputPeerChannel(ch) => types::InputChannel::InputChannel(
                        types::ctor::InputChannel {
                            channel_id: ch.channel_id,
                            access_hash: ch.access_hash,
                        },
                    ),
                    _ => return None,
                };
                match get_channel_document(fc.client.clone(), ch, msg_id).await {
                    Ok(Some(doc)) => {
                        let _ = db.update_client_ref(
                            &rec_id,
                            fc.user_id,
                            ClientDocRef {
                                doc_id: doc.id,
                                access_hash: doc.access_hash,
                                file_reference: doc.file_reference,
                                dc_id: doc.dc_id,
                                photo_thumb_size: doc.photo_thumb_size,
                            },
                        );
                        fc.record_success();
                        Some(fc.user_id)
                    }
                    Ok(None) => None,
                    Err(e) => {
                        let flood = e.to_string().contains("FLOOD");
                        fc.record_error(flood);
                        None
                    }
                }
            })
        });
        let warmed: Vec<u64> = futures::future::join_all(tasks)
            .await
            .into_iter()
            .flatten()
            .collect();
        info!(
            file_id = %record.id,
            warmed = warmed.len(),
            total = self.clients.len(),
            "pre-warmed fleet client_refs for dump channel file"
        );
    }

    pub async fn resolve_channel_input(
        &self,
        fc: &FleetClient,
        flog_chat_id: i64,
    ) -> Option<types::InputChannel> {
        if flog_chat_id >= -1_000_000_000_000 {
            return None;
        }
        let peer = fc.client.resolve_peer_ref(flog_chat_id).await.ok()?;
        match peer {
            types::InputPeer::InputPeerChannel(ch) => Some(types::InputChannel::InputChannel(
                types::ctor::InputChannel {
                    channel_id: ch.channel_id,
                    access_hash: ch.access_hash,
                },
            )),
            _ => None,
        }
    }

    /// Resolve one or more account-specific `DownloadSource`s for streaming.
    /// For channel storage (`-100...`), stripes across every healthy fleet account
    /// that can resolve the message (caching each bot's file reference in `MetaDb`).
    /// For non-channel chats, falls back cleanly to the owning bot.
    pub async fn resolve_sources(
        &self,
        record: &FileRecord,
        db: &MetaDb,
        max_sources: usize,
    ) -> Result<(Vec<DownloadSource>, Vec<ClientLease>), String> {
        let is_channel = record.flog_chat_id < -1_000_000_000_000;
        let mut sources = Vec::new();
        let mut leases = Vec::new();

        if is_channel && self.clients.len() > 1 {
            let start = self.rr_cursor.fetch_add(1, Ordering::Relaxed) % self.clients.len();
            let ts = now_ms();
            // Pass 0 picks healthy clients first; Pass 1 falls back to cooled-down clients only if needed.
            for pass in 0..2 {
                for step in 0..self.clients.len() {
                    if sources.len() >= max_sources {
                        break;
                    }
                    let fc = &self.clients[(start + step) % self.clients.len()];
                    let healthy = fc.is_healthy(ts);
                    if (pass == 0 && !healthy) || (pass == 1 && healthy) {
                        continue;
                    }
                    let channel = self.resolve_channel_input(fc, record.flog_chat_id).await;
                    let refresh = channel.clone().map(|ch| DocumentRefresh {
                        channel: ch,
                        message_id: record.flog_message_id,
                    });

                    if record.client_refs.contains_key(&fc.user_id) {
                        let doc = record.to_sent_document_for(fc.user_id);
                        fc.active_streams.fetch_add(1, Ordering::Relaxed);
                        leases.push(ClientLease { client: fc.clone() });
                        sources.push(DownloadSource {
                            client: fc.client.clone(),
                            dc_id: doc.dc_id,
                            location: doc.location(),
                            refresh,
                        });
                        continue;
                    }

                    if let Some(ch) = channel {
                        match get_channel_document(fc.client.clone(), ch, record.flog_message_id).await {
                            Ok(Some(doc)) => {
                                fc.record_success();
                                let _ = db.update_client_ref(
                                    &record.id,
                                    fc.user_id,
                                    ClientDocRef {
                                        doc_id: doc.id,
                                        access_hash: doc.access_hash,
                                        file_reference: doc.file_reference.clone(),
                                        dc_id: doc.dc_id,
                                        photo_thumb_size: doc.photo_thumb_size.clone(),
                                    },
                                );
                                fc.active_streams.fetch_add(1, Ordering::Relaxed);
                                leases.push(ClientLease { client: fc.clone() });
                                sources.push(DownloadSource {
                                    client: fc.client.clone(),
                                    dc_id: doc.dc_id,
                                    location: doc.location(),
                                    refresh,
                                });
                            }
                            Ok(None) => {}
                            Err(e) => {
                                fc.record_error(e.to_string().contains("FLOOD"));
                            }
                        }
                    }
                }
                if !sources.is_empty() {
                    break;
                }
            }
        }

        if sources.is_empty() {
            let owner = self
                .clients
                .iter()
                .find(|c| c.user_id == record.owner_bot_id)
                .cloned()
                .unwrap_or_else(|| self.pick_client().client.clone());
            let channel = self.resolve_channel_input(&owner, record.flog_chat_id).await;
            let refresh = channel.map(|ch| DocumentRefresh {
                channel: ch,
                message_id: record.flog_message_id,
            });
            let doc = record.to_sent_document_for(owner.user_id);
            owner.active_streams.fetch_add(1, Ordering::Relaxed);
            leases.push(ClientLease {
                client: owner.clone(),
            });
            sources.push(DownloadSource {
                client: owner.client.clone(),
                dc_id: doc.dc_id,
                location: doc.location(),
                refresh,
            });
        }

        Ok((sources, leases))
    }
}
