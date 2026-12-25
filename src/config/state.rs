use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::{self, JoinHandle};

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::de::{Error, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use subtle::ConstantTimeEq;
use tokio::sync::{mpsc, oneshot};

use super::AdminConfig;

mod accounts;

pub use accounts::{
    AccountError, AccountStatus, AdminAccount, AdminPermission, AdminSession, SESSION_TTL_SECS,
};

const DB_FILE: &str = "relay.sqlite";
const MAX_CONFIG_BYTES: usize = 1024 * 1024;
const WRITE_QUEUE: usize = 64;
const READ_POOL: usize = 4;
const SCHEMA_VERSION: i64 = 2;

#[derive(Debug, PartialEq, Eq)]
pub enum StoreError {
    InvalidPatch,
    UnknownAdminKey,
    InvalidAdminValue,
    InvalidEnrollment,
    SecretAlreadySet,
    ReadFailed,
    WriteFailed,
    MissingRootCredentials,
    InvalidRootCredentials,
}

impl fmt::Display for StoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidPatch => {
                "Admin configuration must be a JSON object with valid field types."
            }
            Self::UnknownAdminKey => "Admin configuration contains a key that cannot be managed.",
            Self::InvalidAdminValue => {
                "Admin configuration contains a value outside its allowed range."
            }
            Self::InvalidEnrollment => "Invalid Matchmaking enrollment state.",
            Self::SecretAlreadySet => "Matchmaking credential already assigned.",
            Self::ReadFailed => "Could not read Relay state from DATA_DIR.",
            Self::WriteFailed => "Could not save Relay state to DATA_DIR.",
            Self::MissingRootCredentials => {
                "ADMIN_ROOT_USERNAME and ADMIN_ROOT_PASSWORD are required when the database has no root account."
            }
            Self::InvalidRootCredentials => {
                "ADMIN_ROOT_USERNAME or ADMIN_ROOT_PASSWORD is invalid."
            }
        })
    }
}

impl std::error::Error for StoreError {}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Enrollment {
    verification_code: String,
    server_secret: Option<String>,
    submitted: bool,
}

struct Cache {
    admin: AdminConfig,
    overrides: Map<String, Value>,
    admission_paused: bool,
    enrollment: Enrollment,
}

struct ReadPool {
    connections: Vec<Mutex<Connection>>,
    next: AtomicUsize,
}

struct Inner {
    writes: mpsc::Sender<WriteJob>,
    reads: Arc<ReadPool>,
    cache: RwLock<Cache>,
    _writer: Mutex<Option<JoinHandle<()>>>,
}

type WriteJob = Box<dyn FnOnce(&mut Connection) + Send>;

#[derive(Clone)]
pub struct ConfigStore {
    inner: Arc<Inner>,
}

impl ConfigStore {
    pub(super) fn needs_admin_seed(data_dir: &Path) -> Result<bool, StoreError> {
        let db_path = data_dir.join(DB_FILE);
        if !db_path.exists() {
            return Ok(true);
        }
        let connection = open_connection(&db_path, true)?;
        let overrides = match load_overrides(&connection) {
            Ok(overrides) => overrides,
            Err(_) => return Ok(true),
        };
        Ok(overrides.is_empty()
            || AdminConfig::keys()
                .iter()
                .any(|key| !overrides.contains_key(*key)))
    }

    pub async fn open(data_dir: impl AsRef<Path>, seed: AdminConfig) -> Result<Self, StoreError> {
        let data_dir = data_dir.as_ref().to_owned();
        seed.validate().map_err(|_| StoreError::InvalidAdminValue)?;
        let (store, cache) = tokio::task::spawn_blocking(move || open_sync(&data_dir, seed))
            .await
            .map_err(|_| StoreError::ReadFailed)??;
        *store
            .inner
            .cache
            .write()
            .unwrap_or_else(|error| error.into_inner()) = cache;
        Ok(store)
    }

    pub(crate) fn admission(&self) -> bool {
        self.cache().admission_paused
    }

    pub(crate) async fn save_admission(&self, paused: bool) -> Result<(), StoreError> {
        if self.admission() == paused {
            return Ok(());
        }
        self.write(move |connection| {
            connection
                .execute(
                    "INSERT INTO admission (id, paused) VALUES (1, ?1)
                     ON CONFLICT(id) DO UPDATE SET paused = excluded.paused",
                    params![paused as i64],
                )
                .map_err(|_| StoreError::WriteFailed)?;
            Ok(())
        })
        .await?;
        self.cache_mut().admission_paused = paused;
        Ok(())
    }

    pub(crate) fn verification_code(&self) -> Option<String> {
        let code = self.cache().enrollment.verification_code.clone();
        (!code.is_empty()).then_some(code)
    }

    pub(crate) async fn prepare_enrollment(&self) -> Result<String, StoreError> {
        if let Some(code) = self.verification_code() {
            return Ok(code);
        }
        let verification_code = crate::credentials::token().map_err(|_| StoreError::WriteFailed)?;
        let enrollment = Enrollment {
            verification_code: verification_code.clone(),
            ..Enrollment::default()
        };
        self.persist_enrollment(enrollment).await?;
        Ok(verification_code)
    }

    pub(crate) fn server_secret(&self) -> Option<String> {
        self.cache().enrollment.server_secret.clone()
    }

    pub(crate) fn enrollment_submitted(&self) -> bool {
        self.cache().enrollment.submitted
    }

    pub(crate) async fn mark_enrollment_submitted(&self) -> Result<(), StoreError> {
        let current = self.cache().enrollment.clone();
        self.persist_enrollment(Enrollment {
            verification_code: current.verification_code,
            server_secret: current.server_secret,
            submitted: true,
        })
        .await
    }

    pub(crate) async fn abandon_runtime_credentials(&self) -> Result<(), StoreError> {
        if self.server_secret().is_none() {
            return Ok(());
        }
        let current = self.cache().enrollment.clone();
        self.persist_enrollment(Enrollment {
            verification_code: current.verification_code,
            server_secret: None,
            submitted: false,
        })
        .await
    }

    pub(crate) async fn verify_enrollment(&self, secret: String) -> Result<(), StoreError> {
        if !crate::credentials::valid_token(&secret) || self.verification_code().is_none() {
            return Err(StoreError::InvalidEnrollment);
        }
        if let Some(saved) = self.server_secret() {
            return if bool::from(saved.as_bytes().ct_eq(secret.as_bytes())) {
                Ok(())
            } else {
                Err(StoreError::SecretAlreadySet)
            };
        }
        let current = self.cache().enrollment.clone();
        self.persist_enrollment(Enrollment {
            verification_code: current.verification_code,
            server_secret: Some(secret),
            submitted: true,
        })
        .await
    }

    async fn persist_enrollment(&self, enrollment: Enrollment) -> Result<(), StoreError> {
        let saved = enrollment.clone();
        self.write(move |connection| {
            connection
                .execute(
                    "INSERT INTO enrollment (id, verification_code, server_secret, submitted)
                     VALUES (1, ?1, ?2, ?3)
                     ON CONFLICT(id) DO UPDATE SET
                        verification_code = excluded.verification_code,
                        server_secret = excluded.server_secret,
                        submitted = excluded.submitted",
                    params![
                        saved.verification_code,
                        saved.server_secret,
                        saved.submitted as i64
                    ],
                )
                .map_err(|_| StoreError::WriteFailed)?;
            Ok(())
        })
        .await?;
        self.cache_mut().enrollment = enrollment;
        Ok(())
    }

    pub fn admin(&self) -> AdminConfig {
        self.cache().admin
    }

    /// Writers serialize on the database thread so each update validates and
    /// commits against the latest configuration in SQLite.
    pub async fn patch_admin(&self, json: &[u8]) -> Result<AdminConfig, StoreError> {
        let patch = parse_patch(json)?;
        if patch.is_empty() {
            return Ok(self.admin());
        }
        let (admin, overrides) = self
            .write(move |connection| {
                let transaction = connection
                    .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                    .map_err(|_| StoreError::WriteFailed)?;
                let mut overrides = load_overrides(&transaction)?;
                let current = admin_from_overrides(&overrides)?;
                let admin = apply(current, &patch)?;
                overrides.extend(patch);
                persist_overrides(&transaction, &overrides)?;
                transaction.commit().map_err(|_| StoreError::WriteFailed)?;
                Ok((admin, overrides))
            })
            .await?;
        {
            let mut cache = self.cache_mut();
            cache.admin = admin;
            cache.overrides = overrides;
        }
        Ok(admin)
    }

    pub async fn has_root(&self) -> Result<bool, StoreError> {
        self.read(|connection| {
            connection
                .query_row(
                    "SELECT 1 FROM admin_accounts WHERE is_root = 1 LIMIT 1",
                    [],
                    |_| Ok(()),
                )
                .optional()
                .map(|row| row.is_some())
                .map_err(|_| StoreError::ReadFailed)
        })
        .await
    }

    pub async fn bootstrap_root(
        &self,
        username: Option<&str>,
        password: Option<&str>,
    ) -> Result<(), StoreError> {
        if self.has_root().await? {
            return Ok(());
        }
        let (Some(username), Some(password)) = (username, password) else {
            return Err(StoreError::MissingRootCredentials);
        };
        if !accounts::valid_username(username) || !accounts::valid_password(password) {
            return Err(StoreError::InvalidRootCredentials);
        }
        let username = username.to_owned();
        let password = password.to_owned();
        let password_hash = accounts::hash_password(&password)
            .await
            .map_err(|_| StoreError::WriteFailed)?;
        self.write(move |connection| {
            let exists: bool = connection
                .query_row(
                    "SELECT 1 FROM admin_accounts WHERE is_root = 1 LIMIT 1",
                    [],
                    |_| Ok(()),
                )
                .optional()
                .map_err(|_| StoreError::WriteFailed)?
                .is_some();
            if exists {
                return Ok(());
            }
            connection
                .execute(
                    "INSERT INTO admin_accounts
                        (username, password_hash, is_root, status, permission, created_at)
                     VALUES (?1, ?2, 1, 'active', 'edit', ?3)",
                    params![username, password_hash, accounts::now_rfc3339()],
                )
                .map_err(|_| StoreError::WriteFailed)?;
            Ok(())
        })
        .await
    }

    async fn read<T, F>(&self, operation: F) -> Result<T, StoreError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T, StoreError> + Send + 'static,
    {
        let reads = Arc::clone(&self.inner.reads);
        tokio::task::spawn_blocking(move || reads.with(operation))
            .await
            .map_err(|_| StoreError::ReadFailed)?
    }

    async fn write<T, F>(&self, operation: F) -> Result<T, StoreError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T, StoreError> + Send + 'static,
    {
        let (reply, result) = oneshot::channel();
        self.inner
            .writes
            .send(Box::new(move |connection| {
                let _ = reply.send(operation(connection));
            }))
            .await
            .map_err(|_| StoreError::WriteFailed)?;
        result.await.map_err(|_| StoreError::WriteFailed)?
    }

    fn cache(&self) -> std::sync::RwLockReadGuard<'_, Cache> {
        self.inner
            .cache
            .read()
            .unwrap_or_else(|error| error.into_inner())
    }

    fn cache_mut(&self) -> std::sync::RwLockWriteGuard<'_, Cache> {
        self.inner
            .cache
            .write()
            .unwrap_or_else(|error| error.into_inner())
    }
}

impl ReadPool {
    fn with<T, F>(&self, operation: F) -> Result<T, StoreError>
    where
        F: FnOnce(&Connection) -> Result<T, StoreError>,
    {
        let index = self.next.fetch_add(1, Ordering::Relaxed) % self.connections.len();
        let connection = self.connections[index]
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        operation(&connection)
    }
}

fn open_sync(data_dir: &Path, seed: AdminConfig) -> Result<(ConfigStore, Cache), StoreError> {
    std::fs::create_dir_all(data_dir).map_err(|_| StoreError::WriteFailed)?;
    let db_path = data_dir.join(DB_FILE);
    let mut writer = open_connection(&db_path, false)?;
    migrate(&mut writer)?;
    persist_seed_or_backfill(&mut writer, seed)?;
    let cache = load_cache(&writer)?;
    let mut reads = Vec::with_capacity(READ_POOL);
    for _ in 0..READ_POOL {
        reads.push(Mutex::new(open_connection(&db_path, true)?));
    }
    let (writes, mut queue) = mpsc::channel::<WriteJob>(WRITE_QUEUE);
    let handle = thread::Builder::new()
        .name("relay-sqlite-writer".into())
        .spawn(move || {
            while let Some(job) = queue.blocking_recv() {
                job(&mut writer);
            }
        })
        .map_err(|_| StoreError::WriteFailed)?;
    Ok((
        ConfigStore {
            inner: Arc::new(Inner {
                writes,
                reads: Arc::new(ReadPool {
                    connections: reads,
                    next: AtomicUsize::new(0),
                }),
                cache: RwLock::new(Cache {
                    admin: seed,
                    overrides: Map::new(),
                    admission_paused: false,
                    enrollment: Enrollment::default(),
                }),
                _writer: Mutex::new(Some(handle)),
            }),
        },
        cache,
    ))
}

fn open_connection(path: &Path, read_only: bool) -> Result<Connection, StoreError> {
    let flags = if read_only {
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX
    } else {
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
    };
    let connection = Connection::open_with_flags(path, flags).map_err(|_| {
        if read_only {
            StoreError::ReadFailed
        } else {
            StoreError::WriteFailed
        }
    })?;
    connection
        .busy_timeout(std::time::Duration::from_millis(5000))
        .map_err(|_| StoreError::WriteFailed)?;
    if read_only {
        connection
            .execute_batch(
                "PRAGMA synchronous=NORMAL;
                 PRAGMA foreign_keys=ON;
                 PRAGMA query_only=ON;",
            )
            .map_err(|_| StoreError::ReadFailed)?;
    } else {
        connection
            .execute_batch(
                "PRAGMA journal_mode=WAL;
                 PRAGMA synchronous=NORMAL;
                 PRAGMA foreign_keys=ON;",
            )
            .map_err(|_| StoreError::WriteFailed)?;
    }
    Ok(connection)
}

fn migrate(connection: &mut Connection) -> Result<(), StoreError> {
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY
             );
             CREATE TABLE IF NOT EXISTS admin_overrides (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS enrollment (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                verification_code TEXT NOT NULL,
                server_secret TEXT,
                submitted INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS admission (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                paused INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS admin_accounts (
                username TEXT PRIMARY KEY,
                password_hash TEXT NOT NULL,
                is_root INTEGER NOT NULL,
                status TEXT NOT NULL,
                permission TEXT,
                created_at TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS admin_sessions (
                token TEXT PRIMARY KEY,
                username TEXT NOT NULL,
                expires_at INTEGER NOT NULL,
                FOREIGN KEY (username) REFERENCES admin_accounts(username) ON DELETE CASCADE
             );",
        )
        .map_err(|_| StoreError::WriteFailed)?;
    let version: Option<i64> = connection
        .query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
            row.get(0)
        })
        .optional()
        .map_err(|_| StoreError::ReadFailed)?
        .flatten();
    if version.is_none_or(|current| current < SCHEMA_VERSION) {
        connection
            .execute(
                "INSERT INTO schema_migrations (version) VALUES (?1)",
                params![SCHEMA_VERSION],
            )
            .map_err(|_| StoreError::WriteFailed)?;
    }
    connection
        .execute(
            "INSERT OR IGNORE INTO admission (id, paused) VALUES (1, 0)",
            [],
        )
        .map_err(|_| StoreError::WriteFailed)?;
    Ok(())
}

fn persist_seed_or_backfill(
    connection: &mut Connection,
    seed: AdminConfig,
) -> Result<(), StoreError> {
    let transaction = connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| StoreError::WriteFailed)?;
    let mut overrides = load_overrides(&transaction)?;
    let seed_map = admin_to_overrides(seed)?;
    if overrides.is_empty() {
        persist_overrides(&transaction, &seed_map)?;
    } else {
        let mut changed = false;
        for key in AdminConfig::keys() {
            if !overrides.contains_key(*key) {
                let value = seed_map
                    .get(*key)
                    .cloned()
                    .ok_or(StoreError::InvalidAdminValue)?;
                overrides.insert((*key).to_owned(), value);
                changed = true;
            }
        }
        if changed {
            persist_overrides(&transaction, &overrides)?;
        }
        admin_from_overrides(&overrides)?;
    }
    transaction.commit().map_err(|_| StoreError::WriteFailed)?;
    Ok(())
}

fn load_cache(connection: &Connection) -> Result<Cache, StoreError> {
    let overrides = load_overrides(connection)?;
    let admin = admin_from_overrides(&overrides)?;
    let admission_paused = connection
        .query_row("SELECT paused FROM admission WHERE id = 1", [], |row| {
            row.get::<_, i64>(0)
        })
        .optional()
        .map_err(|_| StoreError::ReadFailed)?
        .unwrap_or(0)
        != 0;
    let enrollment = connection
        .query_row(
            "SELECT verification_code, server_secret, submitted FROM enrollment WHERE id = 1",
            [],
            |row| {
                Ok(Enrollment {
                    verification_code: row.get(0)?,
                    server_secret: row.get(1)?,
                    submitted: row.get::<_, i64>(2)? != 0,
                })
            },
        )
        .optional()
        .map_err(|_| StoreError::ReadFailed)?
        .unwrap_or_default();
    if !enrollment.verification_code.is_empty()
        && (!crate::credentials::valid_token(&enrollment.verification_code)
            || enrollment
                .server_secret
                .as_deref()
                .is_some_and(|secret| !crate::credentials::valid_token(secret)))
    {
        return Err(StoreError::InvalidEnrollment);
    }
    Ok(Cache {
        admin,
        overrides,
        admission_paused,
        enrollment,
    })
}

fn load_overrides(connection: &Connection) -> Result<Map<String, Value>, StoreError> {
    let mut statement = connection
        .prepare("SELECT key, value FROM admin_overrides")
        .map_err(|_| StoreError::ReadFailed)?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|_| StoreError::ReadFailed)?;
    let mut overrides = Map::new();
    for row in rows {
        let (key, value) = row.map_err(|_| StoreError::ReadFailed)?;
        let parsed = serde_json::from_str(&value).map_err(|_| StoreError::ReadFailed)?;
        overrides.insert(key, parsed);
    }
    Ok(overrides)
}

fn persist_overrides(
    connection: &Connection,
    overrides: &Map<String, Value>,
) -> Result<(), StoreError> {
    connection
        .execute("DELETE FROM admin_overrides", [])
        .map_err(|_| StoreError::WriteFailed)?;
    let mut insert = connection
        .prepare("INSERT INTO admin_overrides (key, value) VALUES (?1, ?2)")
        .map_err(|_| StoreError::WriteFailed)?;
    for (key, value) in overrides {
        let encoded = serde_json::to_string(value).map_err(|_| StoreError::WriteFailed)?;
        insert
            .execute(params![key, encoded])
            .map_err(|_| StoreError::WriteFailed)?;
    }
    Ok(())
}

fn parse_patch(bytes: &[u8]) -> Result<Map<String, Value>, StoreError> {
    if bytes.len() > MAX_CONFIG_BYTES || !within_depth_limit(bytes) {
        return Err(StoreError::InvalidPatch);
    }
    let mut json = serde_json::Deserializer::from_slice(bytes);
    let patch = json
        .deserialize_map(PatchVisitor)
        .map_err(|_| StoreError::InvalidPatch)?;
    json.end().map_err(|_| StoreError::InvalidPatch)?;
    Ok(patch)
}

fn within_depth_limit(bytes: &[u8]) -> bool {
    let mut depth: usize = 0;
    let mut quoted = false;
    let mut escaped = false;
    for &byte in bytes {
        if quoted {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                quoted = false;
            }
        } else {
            match byte {
                b'"' => quoted = true,
                b'{' | b'[' => {
                    depth += 1;
                    if depth > 64 {
                        return false;
                    }
                }
                b'}' | b']' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
    }
    true
}

struct PatchVisitor;

impl<'de> Visitor<'de> for PatchVisitor {
    type Value = Map<String, Value>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an Admin configuration object")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut entries: M) -> Result<Self::Value, M::Error> {
        let mut patch = Map::new();
        while let Some((key, value)) = entries.next_entry()? {
            if patch.insert(key, value).is_some() {
                return Err(M::Error::custom("duplicate Admin configuration key"));
            }
        }
        Ok(patch)
    }
}

fn admin_to_overrides(admin: AdminConfig) -> Result<Map<String, Value>, StoreError> {
    match serde_json::to_value(admin).map_err(|_| StoreError::InvalidAdminValue)? {
        Value::Object(fields) => Ok(fields),
        _ => Err(StoreError::InvalidAdminValue),
    }
}

fn admin_from_overrides(overrides: &Map<String, Value>) -> Result<AdminConfig, StoreError> {
    let admin: AdminConfig = serde_json::from_value(Value::Object(overrides.clone()))
        .map_err(|_| StoreError::InvalidAdminValue)?;
    admin
        .validate()
        .map_err(|_| StoreError::InvalidAdminValue)?;
    Ok(admin)
}

fn apply(admin: AdminConfig, patch: &Map<String, Value>) -> Result<AdminConfig, StoreError> {
    let Ok(Value::Object(mut fields)) = serde_json::to_value(admin) else {
        return Err(StoreError::InvalidPatch);
    };
    for (key, value) in patch {
        let current = fields.get_mut(key).ok_or(StoreError::UnknownAdminKey)?;
        match (&*current, value) {
            (Value::Bool(_), Value::Bool(_)) => {}
            (Value::Number(_), Value::Number(number)) if number.is_u64() => {}
            (Value::Number(_), Value::Number(number)) if number.is_i64() => {
                return Err(StoreError::InvalidAdminValue);
            }
            _ => return Err(StoreError::InvalidPatch),
        }
        *current = value.clone();
    }
    let admin: AdminConfig =
        serde_json::from_value(Value::Object(fields)).map_err(|_| StoreError::InvalidAdminValue)?;
    admin
        .validate()
        .map_err(|_| StoreError::InvalidAdminValue)?;
    Ok(admin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn abandon_runtime_credentials_clears_secret_and_submitted() {
        let directory = tempfile::tempdir().expect("create test state directory");
        let store = ConfigStore::open(directory.path(), AdminConfig::default())
            .await
            .expect("open store");
        let code = store
            .prepare_enrollment()
            .await
            .expect("persist verification code");
        let secret = "C".repeat(43);
        store
            .verify_enrollment(secret.clone())
            .await
            .expect("verify");
        assert_eq!(store.server_secret().as_deref(), Some(secret.as_str()));
        assert!(store.enrollment_submitted());

        store
            .abandon_runtime_credentials()
            .await
            .expect("abandon runtime credentials");
        assert!(store.server_secret().is_none());
        assert!(!store.enrollment_submitted());
        assert_eq!(store.verification_code().as_deref(), Some(code.as_str()));

        drop(store);
        let reopened = ConfigStore::open(directory.path(), AdminConfig::default())
            .await
            .expect("reopen store");
        assert!(reopened.server_secret().is_none());
        assert!(!reopened.enrollment_submitted());
        assert_eq!(reopened.verification_code().as_deref(), Some(code.as_str()));
    }

    #[tokio::test]
    async fn abandon_runtime_credentials_without_secret_is_no_op() {
        let directory = tempfile::tempdir().expect("create test state directory");
        let store = ConfigStore::open(directory.path(), AdminConfig::default())
            .await
            .expect("open store");
        let code = store
            .prepare_enrollment()
            .await
            .expect("persist verification code");
        store
            .abandon_runtime_credentials()
            .await
            .expect("no-op abandon");
        assert_eq!(store.verification_code().as_deref(), Some(code.as_str()));
    }
}
