use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use argon2::{
    Argon2,
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::{ConfigStore, StoreError};

pub const SESSION_TTL_SECS: i64 = 12 * 60 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AccountStatus {
    Pending,
    Active,
    Disabled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AdminPermission {
    View,
    Edit,
}

#[derive(Clone, Debug, Serialize)]
pub struct AdminAccount {
    pub username: String,
    pub is_root: bool,
    pub status: AccountStatus,
    pub permission: Option<AdminPermission>,
    pub created_at: String,
}

#[derive(Clone, Debug)]
pub struct AdminSession {
    pub username: String,
    pub is_root: bool,
    pub status: AccountStatus,
    pub permission: Option<AdminPermission>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum AccountError {
    InvalidUsername,
    InvalidPassword,
    UsernameTaken,
    InvalidCredentials,
    Disabled,
    NotFound,
    Forbidden,
    ReadFailed,
    WriteFailed,
}

impl fmt::Display for AccountError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidUsername => "Username is invalid.",
            Self::InvalidPassword => "Password is invalid.",
            Self::UsernameTaken => "Username is already registered.",
            Self::InvalidCredentials => "Invalid username or password.",
            Self::Disabled => "Account is disabled.",
            Self::NotFound => "Account was not found.",
            Self::Forbidden => "This account cannot be changed.",
            Self::ReadFailed => "Could not read Relay state from DATA_DIR.",
            Self::WriteFailed => "Could not save Relay state to DATA_DIR.",
        })
    }
}

impl std::error::Error for AccountError {}

impl From<StoreError> for AccountError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::ReadFailed => Self::ReadFailed,
            _ => Self::WriteFailed,
        }
    }
}

pub(super) fn valid_username(username: &str) -> bool {
    (3..=32).contains(&username.len())
        && username
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

pub(super) fn valid_password(password: &str) -> bool {
    (8..=128).contains(&password.len())
}

pub(super) fn now_rfc3339() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into())
}

pub(super) async fn hash_password(password: &str) -> Result<String, AccountError> {
    let password = password.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut salt = [0u8; 16];
        getrandom::fill(&mut salt).map_err(|_| AccountError::WriteFailed)?;
        let salt = SaltString::encode_b64(&salt).map_err(|_| AccountError::WriteFailed)?;
        Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map(|hash| hash.to_string())
            .map_err(|_| AccountError::WriteFailed)
    })
    .await
    .map_err(|_| AccountError::WriteFailed)?
}

async fn verify_password(password: &str, password_hash: &str) -> Result<bool, AccountError> {
    let password = password.to_owned();
    let password_hash = password_hash.to_owned();
    tokio::task::spawn_blocking(move || {
        let parsed = PasswordHash::new(&password_hash).map_err(|_| AccountError::ReadFailed)?;
        Ok(Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok())
    })
    .await
    .map_err(|_| AccountError::ReadFailed)?
}

fn parse_status(value: &str) -> Result<AccountStatus, AccountError> {
    match value {
        "pending" => Ok(AccountStatus::Pending),
        "active" => Ok(AccountStatus::Active),
        "disabled" => Ok(AccountStatus::Disabled),
        _ => Err(AccountError::ReadFailed),
    }
}

fn parse_permission(value: Option<String>) -> Result<Option<AdminPermission>, AccountError> {
    match value.as_deref() {
        None => Ok(None),
        Some("view") => Ok(Some(AdminPermission::View)),
        Some("edit") => Ok(Some(AdminPermission::Edit)),
        Some(_) => Err(AccountError::ReadFailed),
    }
}

fn permission_str(permission: AdminPermission) -> &'static str {
    match permission {
        AdminPermission::View => "view",
        AdminPermission::Edit => "edit",
    }
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

impl ConfigStore {
    pub async fn register_account(
        &self,
        username: &str,
        password: &str,
    ) -> Result<(), AccountError> {
        if !valid_username(username) {
            return Err(AccountError::InvalidUsername);
        }
        if !valid_password(password) {
            return Err(AccountError::InvalidPassword);
        }
        let username = username.to_owned();
        let password_hash = hash_password(password).await?;
        self.write_account(move |connection| {
            let root_name: Option<String> = connection
                .query_row(
                    "SELECT username FROM admin_accounts WHERE is_root = 1 LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|_| AccountError::WriteFailed)?;
            if root_name.as_deref() == Some(username.as_str()) {
                return Err(AccountError::UsernameTaken);
            }
            let inserted = connection.execute(
                "INSERT INTO admin_accounts
                    (username, password_hash, is_root, status, permission, created_at)
                 VALUES (?1, ?2, 0, 'pending', NULL, ?3)",
                params![username, password_hash, now_rfc3339()],
            );
            match inserted {
                Ok(_) => Ok(()),
                Err(rusqlite::Error::SqliteFailure(error, _))
                    if error.code == rusqlite::ErrorCode::ConstraintViolation =>
                {
                    Err(AccountError::UsernameTaken)
                }
                Err(_) => Err(AccountError::WriteFailed),
            }
        })
        .await
    }

    pub async fn login_account(
        &self,
        username: &str,
        password: &str,
    ) -> Result<(AdminSession, String), AccountError> {
        if !valid_username(username) || !valid_password(password) {
            return Err(AccountError::InvalidCredentials);
        }
        let username = username.to_owned();
        let record = self
            .read_account({
                let username = username.clone();
                move |connection| {
                    connection
                        .query_row(
                            "SELECT password_hash, is_root, status, permission
                             FROM admin_accounts WHERE username = ?1",
                            params![username],
                            |row| {
                                Ok((
                                    row.get::<_, String>(0)?,
                                    row.get::<_, i64>(1)? != 0,
                                    row.get::<_, String>(2)?,
                                    row.get::<_, Option<String>>(3)?,
                                ))
                            },
                        )
                        .optional()
                        .map_err(|_| AccountError::ReadFailed)
                }
            })
            .await?;
        let Some((password_hash, is_root, status, permission)) = record else {
            let _ = hash_password(password).await;
            return Err(AccountError::InvalidCredentials);
        };
        if !verify_password(password, &password_hash).await? {
            return Err(AccountError::InvalidCredentials);
        }
        let status = parse_status(&status)?;
        if status == AccountStatus::Disabled {
            return Err(AccountError::Disabled);
        }
        let session = AdminSession {
            username: username.clone(),
            is_root,
            status,
            permission: parse_permission(permission)?,
        };
        let token = crate::credentials::token().map_err(|_| AccountError::WriteFailed)?;
        let expires_at = now_unix() + SESSION_TTL_SECS;
        let stored = token.clone();
        self.write_account(move |connection| {
            connection
                .execute(
                    "DELETE FROM admin_sessions WHERE expires_at <= ?1",
                    params![now_unix()],
                )
                .map_err(|_| AccountError::WriteFailed)?;
            connection
                .execute(
                    "INSERT INTO admin_sessions (token, username, expires_at) VALUES (?1, ?2, ?3)",
                    params![stored, username, expires_at],
                )
                .map_err(|_| AccountError::WriteFailed)?;
            Ok(())
        })
        .await?;
        Ok((session, token))
    }

    pub async fn logout_session(&self, token: &str) -> Result<(), AccountError> {
        if !crate::credentials::valid_token(token) {
            return Ok(());
        }
        let token = token.to_owned();
        self.write_account(move |connection| {
            connection
                .execute(
                    "DELETE FROM admin_sessions WHERE token = ?1",
                    params![token],
                )
                .map_err(|_| AccountError::WriteFailed)?;
            Ok(())
        })
        .await
    }

    pub async fn session(&self, token: &str) -> Result<Option<AdminSession>, AccountError> {
        if !crate::credentials::valid_token(token) {
            return Ok(None);
        }
        let token = token.to_owned();
        self.read_account(move |connection| {
            let row = connection
                .query_row(
                    "SELECT a.username, a.is_root, a.status, a.permission, s.expires_at
                     FROM admin_sessions s
                     JOIN admin_accounts a ON a.username = s.username
                     WHERE s.token = ?1",
                    params![token],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, i64>(1)? != 0,
                            row.get::<_, String>(2)?,
                            row.get::<_, Option<String>>(3)?,
                            row.get::<_, i64>(4)?,
                        ))
                    },
                )
                .optional()
                .map_err(|_| AccountError::ReadFailed)?;
            let Some((username, is_root, status, permission, expires_at)) = row else {
                return Ok(None);
            };
            if expires_at <= now_unix() {
                return Ok(None);
            }
            let status = parse_status(&status)?;
            if status == AccountStatus::Disabled {
                return Ok(None);
            }
            Ok(Some(AdminSession {
                username,
                is_root,
                status,
                permission: parse_permission(permission)?,
            }))
        })
        .await
    }

    pub async fn change_password(
        &self,
        username: &str,
        current_password: &str,
        new_password: &str,
        keep_token: &str,
    ) -> Result<(), AccountError> {
        if !valid_password(new_password) || new_password == current_password {
            return Err(AccountError::InvalidPassword);
        }
        let username = username.to_owned();
        let password_hash = self
            .read_account({
                let username = username.clone();
                move |connection| {
                    connection
                        .query_row(
                            "SELECT password_hash FROM admin_accounts WHERE username = ?1",
                            params![username],
                            |row| row.get::<_, String>(0),
                        )
                        .optional()
                        .map_err(|_| AccountError::ReadFailed)
                }
            })
            .await?
            .ok_or(AccountError::NotFound)?;
        if !verify_password(current_password, &password_hash).await? {
            return Err(AccountError::InvalidCredentials);
        }
        let new_hash = hash_password(new_password).await?;
        let keep_token = keep_token.to_owned();
        self.write_account(move |connection| {
            let transaction = connection
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(|_| AccountError::WriteFailed)?;
            transaction
                .execute(
                    "UPDATE admin_accounts SET password_hash = ?1 WHERE username = ?2",
                    params![new_hash, username],
                )
                .map_err(|_| AccountError::WriteFailed)?;
            transaction
                .execute(
                    "DELETE FROM admin_sessions WHERE username = ?1 AND token != ?2",
                    params![username, keep_token],
                )
                .map_err(|_| AccountError::WriteFailed)?;
            transaction
                .commit()
                .map_err(|_| AccountError::WriteFailed)?;
            Ok(())
        })
        .await
    }

    pub async fn list_accounts(&self, pending: bool) -> Result<Vec<AdminAccount>, AccountError> {
        self.read_account(move |connection| {
            let sql = if pending {
                "SELECT username, is_root, status, permission, created_at
                 FROM admin_accounts WHERE status = 'pending' ORDER BY created_at, username"
            } else {
                "SELECT username, is_root, status, permission, created_at
                 FROM admin_accounts
                 WHERE is_root = 0 AND status IN ('active', 'disabled')
                 ORDER BY username"
            };
            let mut statement = connection
                .prepare(sql)
                .map_err(|_| AccountError::ReadFailed)?;
            let rows = statement
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)? != 0,
                        row.get::<_, String>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, String>(4)?,
                    ))
                })
                .map_err(|_| AccountError::ReadFailed)?;
            let mut accounts = Vec::new();
            for row in rows {
                let (username, is_root, status, permission, created_at) =
                    row.map_err(|_| AccountError::ReadFailed)?;
                accounts.push(AdminAccount {
                    username,
                    is_root,
                    status: parse_status(&status)?,
                    permission: parse_permission(permission)?,
                    created_at,
                });
            }
            Ok(accounts)
        })
        .await
    }

    pub async fn approve_account(
        &self,
        username: &str,
        permission: AdminPermission,
    ) -> Result<(), AccountError> {
        self.update_non_root(username, move |connection, username| {
            let updated = connection
                .execute(
                    "UPDATE admin_accounts
                     SET status = 'active', permission = ?1
                     WHERE username = ?2 AND is_root = 0 AND status = 'pending'",
                    params![permission_str(permission), username],
                )
                .map_err(|_| AccountError::WriteFailed)?;
            if updated == 0 {
                Err(AccountError::NotFound)
            } else {
                Ok(())
            }
        })
        .await
    }

    pub async fn set_permission(
        &self,
        username: &str,
        permission: AdminPermission,
    ) -> Result<(), AccountError> {
        self.update_non_root(username, move |connection, username| {
            let updated = connection
                .execute(
                    "UPDATE admin_accounts
                     SET permission = ?1
                     WHERE username = ?2 AND is_root = 0 AND status IN ('active', 'disabled')",
                    params![permission_str(permission), username],
                )
                .map_err(|_| AccountError::WriteFailed)?;
            if updated == 0 {
                Err(AccountError::NotFound)
            } else {
                Ok(())
            }
        })
        .await
    }

    pub async fn disable_account(&self, username: &str) -> Result<(), AccountError> {
        self.update_non_root(username, |connection, username| {
            let transaction = connection
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(|_| AccountError::WriteFailed)?;
            let updated = transaction
                .execute(
                    "UPDATE admin_accounts SET status = 'disabled'
                     WHERE username = ?1 AND is_root = 0 AND status = 'active'",
                    params![username],
                )
                .map_err(|_| AccountError::WriteFailed)?;
            if updated == 0 {
                return Err(AccountError::NotFound);
            }
            transaction
                .execute(
                    "DELETE FROM admin_sessions WHERE username = ?1",
                    params![username],
                )
                .map_err(|_| AccountError::WriteFailed)?;
            transaction
                .commit()
                .map_err(|_| AccountError::WriteFailed)?;
            Ok(())
        })
        .await
    }

    pub async fn enable_account(&self, username: &str) -> Result<(), AccountError> {
        self.update_non_root(username, |connection, username| {
            let updated = connection
                .execute(
                    "UPDATE admin_accounts SET status = 'active'
                     WHERE username = ?1 AND is_root = 0 AND status = 'disabled'",
                    params![username],
                )
                .map_err(|_| AccountError::WriteFailed)?;
            if updated == 0 {
                Err(AccountError::NotFound)
            } else {
                Ok(())
            }
        })
        .await
    }

    pub async fn delete_account(&self, username: &str) -> Result<(), AccountError> {
        self.update_non_root(username, |connection, username| {
            let deleted = connection
                .execute(
                    "DELETE FROM admin_accounts WHERE username = ?1 AND is_root = 0",
                    params![username],
                )
                .map_err(|_| AccountError::WriteFailed)?;
            if deleted == 0 {
                Err(AccountError::NotFound)
            } else {
                Ok(())
            }
        })
        .await
    }

    async fn update_non_root<F>(&self, username: &str, operation: F) -> Result<(), AccountError>
    where
        F: FnOnce(&mut rusqlite::Connection, &str) -> Result<(), AccountError> + Send + 'static,
    {
        if !valid_username(username) {
            return Err(AccountError::NotFound);
        }
        let username = username.to_owned();
        self.write_account(move |connection| {
            let is_root: Option<i64> = connection
                .query_row(
                    "SELECT is_root FROM admin_accounts WHERE username = ?1",
                    params![username],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|_| AccountError::WriteFailed)?;
            match is_root {
                Some(1) => Err(AccountError::Forbidden),
                Some(_) => operation(connection, &username),
                None => Err(AccountError::NotFound),
            }
        })
        .await
    }

    async fn read_account<T, F>(&self, operation: F) -> Result<T, AccountError>
    where
        T: Send + 'static,
        F: FnOnce(&rusqlite::Connection) -> Result<T, AccountError> + Send + 'static,
    {
        let reads = std::sync::Arc::clone(&self.inner.reads);
        tokio::task::spawn_blocking(move || reads.with_account(operation))
            .await
            .map_err(|_| AccountError::ReadFailed)?
    }

    async fn write_account<T, F>(&self, operation: F) -> Result<T, AccountError>
    where
        T: Send + 'static,
        F: FnOnce(&mut rusqlite::Connection) -> Result<T, AccountError> + Send + 'static,
    {
        let (reply, result) = tokio::sync::oneshot::channel();
        self.inner
            .writes
            .send(Box::new(move |connection| {
                let _ = reply.send(operation(connection));
            }))
            .await
            .map_err(|_| AccountError::WriteFailed)?;
        result.await.map_err(|_| AccountError::WriteFailed)?
    }
}

impl super::ReadPool {
    fn with_account<T, F>(&self, operation: F) -> Result<T, AccountError>
    where
        F: FnOnce(&rusqlite::Connection) -> Result<T, AccountError>,
    {
        let index = self.next.load(std::sync::atomic::Ordering::Relaxed) % self.connections.len();
        self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let connection = self.connections[index]
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        operation(&connection)
    }
}
