use crate::utils::{random_file_id, unix_now};
use redb::{Database, ReadableTable, ReadableTableMetadata, TableDefinition};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::{Arc, RwLock};

const FILES: TableDefinition<&str, &str> = TableDefinition::new("files");
const FILES_BY_USER_DOC: TableDefinition<&str, &str> = TableDefinition::new("files_by_user_doc");
const FILES_BY_MSG: TableDefinition<i32, &str> = TableDefinition::new("files_by_msg");
const USERS: TableDefinition<i64, &str> = TableDefinition::new("users");
const BANS: TableDefinition<i64, u64> = TableDefinition::new("bans");
const PREMIUM: TableDefinition<i64, u64> = TableDefinition::new("premium");
const BANNED_CHANNELS: TableDefinition<i64, u64> = TableDefinition::new("banned_channels");

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClientDocRef {
    pub doc_id: i64,
    pub access_hash: i64,
    pub file_reference: Vec<u8>,
    pub dc_id: i32,
    pub photo_thumb_size: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FileRecord {
    pub id: String,
    pub hash6: String,
    pub user_id: i64,
    pub source_chat_id: i64,
    pub flog_chat_id: i64,
    pub flog_message_id: i32,
    pub doc_id: i64,
    pub access_hash: i64,
    pub file_reference: Vec<u8>,
    pub dc_id: i32,
    pub size: u64,
    pub mime_type: String,
    pub file_name: String,
    pub supports_streaming: bool,
    pub photo_thumb_size: Option<String>,
    pub created_at: u64,
    pub expires_at: Option<u64>,
    pub owner_bot_id: u64,
    pub client_refs: BTreeMap<u64, ClientDocRef>,
}

impl FileRecord {
    pub fn is_expired(&self, now: u64) -> bool {
        self.expires_at.is_some_and(|exp| now >= exp)
    }

    pub fn to_sent_document_for(&self, bot_user_id: u64) -> auragram::SentDocument {
        if let Some(r) = self.client_refs.get(&bot_user_id) {
            auragram::SentDocument {
                id: r.doc_id,
                access_hash: r.access_hash,
                file_reference: r.file_reference.clone(),
                dc_id: r.dc_id,
                size: self.size,
                message_id: Some(self.flog_message_id),
                mime_type: self.mime_type.clone(),
                file_name: Some(self.file_name.clone()),
                supports_streaming: self.supports_streaming,
                photo_thumb_size: r.photo_thumb_size.clone(),
            }
        } else {
            auragram::SentDocument {
                id: self.doc_id,
                access_hash: self.access_hash,
                file_reference: self.file_reference.clone(),
                dc_id: self.dc_id,
                size: self.size,
                message_id: Some(self.flog_message_id),
                mime_type: self.mime_type.clone(),
                file_name: Some(self.file_name.clone()),
                supports_streaming: self.supports_streaming,
                photo_thumb_size: self.photo_thumb_size.clone(),
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UserRecord {
    pub id: i64,
    pub first_name: String,
    pub username: Option<String>,
    pub joined_at: u64,
    pub links: u64,
    #[serde(default)]
    pub daily_links: u64,
    #[serde(default)]
    pub daily_day: u64,
}

#[derive(Clone)]
pub struct MetaDb {
    db: Arc<Database>,
    premium_cache: Arc<RwLock<HashSet<i64>>>,
}

impl MetaDb {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        let db = Database::create(path).map_err(|e| format!("failed to open metadata db: {e}"))?;
        let tx = db
            .begin_write()
            .map_err(|e| format!("metadata init write tx failed: {e}"))?;
        {
            let _ = tx.open_table(FILES).map_err(|e| e.to_string())?;
            let _ = tx.open_table(FILES_BY_USER_DOC).map_err(|e| e.to_string())?;
            let _ = tx.open_table(FILES_BY_MSG).map_err(|e| e.to_string())?;
            let _ = tx.open_table(USERS).map_err(|e| e.to_string())?;
            let _ = tx.open_table(BANS).map_err(|e| e.to_string())?;
            let _ = tx.open_table(PREMIUM).map_err(|e| e.to_string())?;
            let _ = tx.open_table(BANNED_CHANNELS).map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        let mut prem_set = HashSet::new();
        {
            let rtx = db.begin_read().map_err(|e| e.to_string())?;
            let table = rtx.open_table(PREMIUM).map_err(|e| e.to_string())?;
            for entry in table.iter().map_err(|e| e.to_string())? {
                let (k, _) = entry.map_err(|e| e.to_string())?;
                prem_set.insert(k.value());
            }
        }
        Ok(Self {
            db: Arc::new(db),
            premium_cache: Arc::new(RwLock::new(prem_set)),
        })
    }

    pub fn upsert_user(&self, id: i64, first_name: String, username: Option<String>) -> Result<bool, String> {
        let tx = self.db.begin_write().map_err(|e| e.to_string())?;
        let is_new;
        {
            let mut users = tx.open_table(USERS).map_err(|e| e.to_string())?;
            let existing = users
                .get(id)
                .map_err(|e| e.to_string())?
                .and_then(|g| serde_json::from_str::<UserRecord>(g.value()).ok());
            let record = match existing {
                Some(mut u) => {
                    is_new = false;
                    let is_fallback = first_name == format!("user_{id}");
                    if !is_fallback || u.first_name.trim().is_empty() {
                        u.first_name = first_name;
                    }
                    if username.is_some() {
                        u.username = username;
                    }
                    u
                }
                None => {
                    is_new = true;
                    UserRecord {
                        id,
                        first_name,
                        username,
                        joined_at: unix_now(),
                        links: 0,
                        daily_links: 0,
                        daily_day: unix_now() / 86_400,
                    }
                }
            };
            let json = serde_json::to_string(&record).map_err(|e| e.to_string())?;
            users.insert(id, json.as_str()).map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(is_new)
    }

    pub fn get_user(&self, id: i64) -> Result<Option<UserRecord>, String> {
        let tx = self.db.begin_read().map_err(|e| e.to_string())?;
        let users = tx.open_table(USERS).map_err(|e| e.to_string())?;
        let raw = users
            .get(id)
            .map_err(|e| e.to_string())?
            .map(|g| g.value().to_string());
        Ok(raw.and_then(|s| serde_json::from_str::<UserRecord>(&s).ok()))
    }

    pub fn user_daily_links(&self, id: i64) -> Result<u64, String> {
        let today = unix_now() / 86_400;
        Ok(self
            .get_user(id)?
            .filter(|u| u.daily_day == today)
            .map(|u| u.daily_links)
            .unwrap_or(0))
    }

    pub fn all_user_ids(&self) -> Result<Vec<i64>, String> {
        let tx = self.db.begin_read().map_err(|e| e.to_string())?;
        let users = tx.open_table(USERS).map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for entry in users.iter().map_err(|e| e.to_string())? {
            let (k, _) = entry.map_err(|e| e.to_string())?;
            out.push(k.value());
        }
        Ok(out)
    }

    pub fn total_users(&self) -> Result<u64, String> {
        let tx = self.db.begin_read().map_err(|e| e.to_string())?;
        let users = tx.open_table(USERS).map_err(|e| e.to_string())?;
        users.len().map_err(|e| e.to_string())
    }

    pub fn ban_user(&self, id: i64) -> Result<(), String> {
        let tx = self.db.begin_write().map_err(|e| e.to_string())?;
        {
            let mut table = tx.open_table(BANS).map_err(|e| e.to_string())?;
            table.insert(id, unix_now()).map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn unban_user(&self, id: i64) -> Result<bool, String> {
        let tx = self.db.begin_write().map_err(|e| e.to_string())?;
        let removed = {
            let mut table = tx.open_table(BANS).map_err(|e| e.to_string())?;
            table.remove(id).map_err(|e| e.to_string())?.is_some()
        };
        tx.commit().map_err(|e| e.to_string())?;
        Ok(removed)
    }

    pub fn is_banned(&self, id: i64) -> Result<bool, String> {
        let tx = self.db.begin_read().map_err(|e| e.to_string())?;
        let table = tx.open_table(BANS).map_err(|e| e.to_string())?;
        Ok(table.get(id).map_err(|e| e.to_string())?.is_some())
    }

    pub fn total_banned(&self) -> Result<u64, String> {
        let tx = self.db.begin_read().map_err(|e| e.to_string())?;
        let table = tx.open_table(BANS).map_err(|e| e.to_string())?;
        table.len().map_err(|e| e.to_string())
    }

    pub fn set_premium(&self, id: i64, enabled: bool) -> Result<(), String> {
        let tx = self.db.begin_write().map_err(|e| e.to_string())?;
        {
            let mut table = tx.open_table(PREMIUM).map_err(|e| e.to_string())?;
            if enabled {
                table.insert(id, unix_now()).map_err(|e| e.to_string())?;
            } else {
                table.remove(id).map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        if let Ok(mut cache) = self.premium_cache.write() {
            if enabled {
                cache.insert(id);
            } else {
                cache.remove(&id);
            }
        }
        Ok(())
    }

    pub fn is_premium(&self, id: i64) -> Result<bool, String> {
        if let Ok(cache) = self.premium_cache.read() {
            return Ok(cache.contains(&id));
        }
        let tx = self.db.begin_read().map_err(|e| e.to_string())?;
        let table = tx.open_table(PREMIUM).map_err(|e| e.to_string())?;
        Ok(table.get(id).map_err(|e| e.to_string())?.is_some())
    }

    pub fn is_channel_banned(&self, chat_id: i64) -> Result<bool, String> {
        let tx = self.db.begin_read().map_err(|e| e.to_string())?;
        let table = tx.open_table(BANNED_CHANNELS).map_err(|e| e.to_string())?;
        Ok(table.get(chat_id).map_err(|e| e.to_string())?.is_some())
    }

    /// Insert or return existing deduplicated record for `(user_id, doc_id)` if unexpired.
    pub fn add_file(&self, mut record: FileRecord) -> Result<(FileRecord, bool), String> {
        let user_doc_key = format!("{}:{}", record.user_id, record.doc_id);
        let now = unix_now();
        let tx = self.db.begin_write().map_err(|e| e.to_string())?;
        let result = {
            let mut files = tx.open_table(FILES).map_err(|e| e.to_string())?;
            let mut by_user_doc = tx.open_table(FILES_BY_USER_DOC).map_err(|e| e.to_string())?;
            let mut by_msg = tx.open_table(FILES_BY_MSG).map_err(|e| e.to_string())?;
            let mut users = tx.open_table(USERS).map_err(|e| e.to_string())?;

            let existing_id = by_user_doc
                .get(user_doc_key.as_str())
                .map_err(|e| e.to_string())?
                .map(|g| g.value().to_string());
            if let Some(existing_id) = existing_id {
                let existing = files
                    .get(existing_id.as_str())
                    .map_err(|e| e.to_string())?
                    .and_then(|g| serde_json::from_str::<FileRecord>(g.value()).ok());
                if let Some(existing) = existing {
                    if !existing.is_expired(now) {
                        return Ok((existing, false));
                    }
                }
            }

            if record.id.is_empty() {
                let mut candidate = random_file_id();
                while files.get(candidate.as_str()).map_err(|e| e.to_string())?.is_some() {
                    candidate = random_file_id();
                }
                record.id = candidate;
            }
            let json = serde_json::to_string(&record).map_err(|e| e.to_string())?;
            files
                .insert(record.id.as_str(), json.as_str())
                .map_err(|e| e.to_string())?;
            by_user_doc
                .insert(user_doc_key.as_str(), record.id.as_str())
                .map_err(|e| e.to_string())?;
            by_msg
                .insert(record.flog_message_id, record.id.as_str())
                .map_err(|e| e.to_string())?;

            let existing_user = users
                .get(record.user_id)
                .map_err(|e| e.to_string())?
                .map(|g| g.value().to_string());
            if let Some(user_json) = existing_user {
                if let Ok(mut u) = serde_json::from_str::<UserRecord>(&user_json) {
                    let today = now / 86_400;
                    if u.daily_day != today {
                        u.daily_day = today;
                        u.daily_links = 0;
                    }
                    u.links = u.links.saturating_add(1);
                    u.daily_links = u.daily_links.saturating_add(1);
                    let updated = serde_json::to_string(&u).map_err(|e| e.to_string())?;
                    users
                        .insert(record.user_id, updated.as_str())
                        .map_err(|e| e.to_string())?;
                }
            }
            (record, true)
        };
        tx.commit().map_err(|e| e.to_string())?;
        Ok(result)
    }

    pub fn update_client_ref(
        &self,
        id: &str,
        bot_user_id: u64,
        doc_ref: ClientDocRef,
    ) -> Result<(), String> {
        let tx = self.db.begin_write().map_err(|e| e.to_string())?;
        {
            let mut files = tx.open_table(FILES).map_err(|e| e.to_string())?;
            let current = files
                .get(id)
                .map_err(|e| e.to_string())?
                .map(|g| g.value().to_string());
            if let Some(raw) = current {
                let mut rec: FileRecord =
                    serde_json::from_str(&raw).map_err(|e| e.to_string())?;
                rec.client_refs.insert(bot_user_id, doc_ref);
                let updated = serde_json::to_string(&rec).map_err(|e| e.to_string())?;
                files.insert(id, updated.as_str()).map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn get_file(&self, id: &str) -> Result<Option<FileRecord>, String> {
        let tx = self.db.begin_read().map_err(|e| e.to_string())?;
        let files = tx.open_table(FILES).map_err(|e| e.to_string())?;
        let raw = files
            .get(id)
            .map_err(|e| e.to_string())?
            .map(|g| g.value().to_string());
        let Some(raw) = raw else {
            return Ok(None);
        };
        let rec: FileRecord = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        if rec.is_expired(unix_now()) {
            return Ok(None);
        }
        Ok(Some(rec))
    }

    pub fn get_file_by_msg_id(&self, msg_id: i32) -> Result<Option<FileRecord>, String> {
        let tx = self.db.begin_read().map_err(|e| e.to_string())?;
        let by_msg = tx.open_table(FILES_BY_MSG).map_err(|e| e.to_string())?;
        let id = by_msg
            .get(msg_id)
            .map_err(|e| e.to_string())?
            .map(|g| g.value().to_string());
        let Some(id) = id else {
            return Ok(None);
        };
        let files = tx.open_table(FILES).map_err(|e| e.to_string())?;
        let raw = files
            .get(id.as_str())
            .map_err(|e| e.to_string())?
            .map(|g| g.value().to_string());
        let Some(raw) = raw else {
            return Ok(None);
        };
        let rec: FileRecord = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        if rec.is_expired(unix_now()) {
            return Ok(None);
        }
        Ok(Some(rec))
    }

    pub fn delete_file(&self, id: &str) -> Result<Option<FileRecord>, String> {
        let tx = self.db.begin_write().map_err(|e| e.to_string())?;
        let removed = {
            let mut files = tx.open_table(FILES).map_err(|e| e.to_string())?;
            let mut by_user_doc = tx.open_table(FILES_BY_USER_DOC).map_err(|e| e.to_string())?;
            let mut by_msg = tx.open_table(FILES_BY_MSG).map_err(|e| e.to_string())?;
            let raw = files
                .remove(id)
                .map_err(|e| e.to_string())?
                .map(|g| g.value().to_string());
            if let Some(raw) = raw {
                let rec: FileRecord = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
                let key = format!("{}:{}", rec.user_id, rec.doc_id);
                let _ = by_user_doc.remove(key.as_str());
                let _ = by_msg.remove(rec.flog_message_id);
                Some(rec)
            } else {
                None
            }
        };
        tx.commit().map_err(|e| e.to_string())?;
        Ok(removed)
    }

    pub fn list_user_files(
        &self,
        user_id: i64,
        page: usize,
        page_size: usize,
    ) -> Result<(Vec<FileRecord>, usize), String> {
        let now = unix_now();
        let tx = self.db.begin_read().map_err(|e| e.to_string())?;
        let files = tx.open_table(FILES).map_err(|e| e.to_string())?;
        let mut all = Vec::new();
        for entry in files.iter().map_err(|e| e.to_string())? {
            let (_, v) = entry.map_err(|e| e.to_string())?;
            if let Ok(rec) = serde_json::from_str::<FileRecord>(v.value()) {
                if rec.user_id == user_id && !rec.is_expired(now) {
                    all.push(rec);
                }
            }
        }
        all.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| b.id.cmp(&a.id)));
        let total = all.len();
        let page = page.max(1);
        let page_size = page_size.max(1);
        let start = (page - 1).saturating_mul(page_size).min(total);
        let end = (start + page_size).min(total);
        Ok((all[start..end].to_vec(), total))
    }

    pub fn total_files(&self) -> Result<u64, String> {
        let tx = self.db.begin_read().map_err(|e| e.to_string())?;
        let files = tx.open_table(FILES).map_err(|e| e.to_string())?;
        files.len().map_err(|e| e.to_string())
    }

    pub fn drain_expired(&self, now: u64) -> Result<Vec<FileRecord>, String> {
        let tx = self.db.begin_write().map_err(|e| e.to_string())?;
        let mut expired = Vec::new();
        {
            let mut files = tx.open_table(FILES).map_err(|e| e.to_string())?;
            let mut by_user_doc = tx.open_table(FILES_BY_USER_DOC).map_err(|e| e.to_string())?;
            let mut by_msg = tx.open_table(FILES_BY_MSG).map_err(|e| e.to_string())?;
            let mut to_remove = Vec::new();
            for entry in files.iter().map_err(|e| e.to_string())? {
                let (k, v) = entry.map_err(|e| e.to_string())?;
                if let Ok(rec) = serde_json::from_str::<FileRecord>(v.value()) {
                    if rec.is_expired(now) {
                        to_remove.push((k.value().to_string(), rec));
                    }
                }
            }
            for (id, rec) in to_remove {
                let _ = files.remove(id.as_str());
                let key = format!("{}:{}", rec.user_id, rec.doc_id);
                let _ = by_user_doc.remove(key.as_str());
                let _ = by_msg.remove(rec.flog_message_id);
                expired.push(rec);
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(expired)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_db_path(label: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("aurastream-test-{label}-{nanos}.redb"))
    }

    fn sample_record(user_id: i64, doc_id: i64, msg_id: i32, expires_at: Option<u64>) -> FileRecord {
        FileRecord {
            id: String::new(),
            hash6: "abcdef".into(),
            user_id,
            source_chat_id: user_id,
            flog_chat_id: -100123456,
            flog_message_id: msg_id,
            doc_id,
            access_hash: 99,
            file_reference: vec![1, 2, 3],
            dc_id: 5,
            size: 1024,
            mime_type: "video/mp4".into(),
            file_name: format!("file-{msg_id}.mp4"),
            supports_streaming: true,
            photo_thumb_size: None,
            created_at: unix_now(),
            expires_at,
            owner_bot_id: 111,
            client_refs: BTreeMap::new(),
        }
    }

    #[test]
    fn crud_dedup_pagination_and_expiry_work() {
        let path = temp_db_path("crud");
        let db = MetaDb::open(&path).unwrap();

        assert!(db.upsert_user(10, "Alice".into(), Some("alice".into())).unwrap());
        assert!(!db.upsert_user(10, "Alice2".into(), None).unwrap());
        assert_eq!(db.total_users().unwrap(), 1);

        db.ban_user(99).unwrap();
        assert!(db.is_banned(99).unwrap());
        assert!(db.unban_user(99).unwrap());
        assert!(!db.is_banned(99).unwrap());

        db.set_premium(10, true).unwrap();
        assert!(db.is_premium(10).unwrap());

        let (r1, created1) = db.add_file(sample_record(10, 500, 1, None)).unwrap();
        assert!(created1);
        let (r1_dup, created_dup) = db.add_file(sample_record(10, 500, 2, None)).unwrap();
        assert!(!created_dup);
        assert_eq!(r1.id, r1_dup.id);

        let (r2, _) = db.add_file(sample_record(10, 501, 3, Some(unix_now() + 3600))).unwrap();
        assert_eq!(db.get_file_by_msg_id(3).unwrap().unwrap().id, r2.id);

        let (page1, total) = db.list_user_files(10, 1, 1).unwrap();
        assert_eq!(total, 2);
        assert_eq!(page1.len(), 1);
        assert_eq!(db.user_daily_links(10).unwrap(), 2);

        let (expired_rec, _) = db.add_file(sample_record(10, 502, 4, Some(1))).unwrap();
        assert!(db.get_file(&expired_rec.id).unwrap().is_none());
        let drained = db.drain_expired(unix_now()).unwrap();
        assert_eq!(drained.len(), 1);
        assert_eq!(drained[0].id, expired_rec.id);

        assert!(db.delete_file(&r1.id).unwrap().is_some());
        assert!(db.get_file(&r1.id).unwrap().is_none());
        let _ = std::fs::remove_file(&path);
    }
}
