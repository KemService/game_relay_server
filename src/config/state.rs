use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde::de::{Error, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use subtle::ConstantTimeEq;
use tempfile::NamedTempFile;

use super::AdminConfig;

const ADMIN_CONFIG_FILE: &str = "admin_config.json";
const ENROLLMENT_FILE: &str = "matchmaking_enrollment.json";
const ADMISSION_FILE: &str = "admission_paused";
const MAX_CONFIG_BYTES: usize = 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum StoreError {
    InvalidPatch,
    UnknownAdminKey,
    InvalidAdminValue,
    InvalidEnrollment,
    SecretAlreadySet,
    ReadFailed,
    WriteFailed,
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
        })
    }
}

impl std::error::Error for StoreError {}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Enrollment {
    verification_code: String,
    server_secret: Option<String>,
    submitted: bool,
}

pub struct ConfigStore {
    data_dir: PathBuf,
    admin: AdminConfig,
    overrides: Map<String, Value>,
    admission_paused: bool,
    enrollment: Enrollment,
}

impl ConfigStore {
    pub fn open(data_dir: impl AsRef<Path>, baseline: AdminConfig) -> Result<Self, StoreError> {
        let data_dir = data_dir.as_ref();
        baseline
            .validate()
            .map_err(|_| StoreError::InvalidAdminValue)?;
        let overrides = match read(&data_dir.join(ADMIN_CONFIG_FILE))? {
            Some(bytes) => parse_patch(&bytes)?,
            None => Map::new(),
        };
        let admin = apply(baseline, &overrides)?;
        let enrollment = match read(&data_dir.join(ENROLLMENT_FILE))? {
            None => Enrollment::default(),
            Some(bytes) => {
                let enrollment: Enrollment =
                    serde_json::from_slice(&bytes).map_err(|_| StoreError::InvalidEnrollment)?;
                if !crate::credentials::valid_token(&enrollment.verification_code)
                    || enrollment
                        .server_secret
                        .as_deref()
                        .is_some_and(|secret| !crate::credentials::valid_token(secret))
                {
                    return Err(StoreError::InvalidEnrollment);
                }
                enrollment
            }
        };
        let admission_paused = match read(&data_dir.join(ADMISSION_FILE))?.as_deref() {
            None | Some(b"false") => false,
            Some(b"true") => true,
            Some(_) => return Err(StoreError::ReadFailed),
        };
        Ok(Self {
            data_dir: data_dir.to_owned(),
            admin,
            overrides,
            admission_paused,
            enrollment,
        })
    }

    pub(crate) fn admission(&self) -> bool {
        self.admission_paused
    }

    pub(crate) fn save_admission(&mut self, paused: bool) -> Result<(), StoreError> {
        if self.admission_paused != paused {
            replace(
                &self.data_dir,
                ADMISSION_FILE,
                if paused { b"true" } else { b"false" },
            )?;
            self.admission_paused = paused;
        }
        Ok(())
    }

    pub(crate) fn verification_code(&self) -> Option<&str> {
        let code = self.enrollment.verification_code.as_str();
        (!code.is_empty()).then_some(code)
    }

    pub(crate) fn prepare_enrollment(&mut self) -> Result<String, StoreError> {
        if let Some(code) = self.verification_code() {
            return Ok(code.to_owned());
        }
        let verification_code = crate::credentials::token().map_err(|_| StoreError::WriteFailed)?;
        self.save_enrollment(Enrollment {
            verification_code: verification_code.clone(),
            ..Enrollment::default()
        })?;
        Ok(verification_code)
    }

    pub(crate) fn server_secret(&self) -> Option<&str> {
        self.enrollment.server_secret.as_deref()
    }

    pub(crate) fn enrollment_submitted(&self) -> bool {
        self.enrollment.submitted
    }

    pub(crate) fn mark_enrollment_submitted(&mut self) -> Result<(), StoreError> {
        self.save_enrollment(Enrollment {
            verification_code: self.enrollment.verification_code.clone(),
            server_secret: self.enrollment.server_secret.clone(),
            submitted: true,
        })
    }

    pub(crate) fn abandon_runtime_credentials(&mut self) -> Result<(), StoreError> {
        if self.server_secret().is_none() {
            return Ok(());
        }
        self.save_enrollment(Enrollment {
            verification_code: self.enrollment.verification_code.clone(),
            server_secret: None,
            submitted: false,
        })
    }

    pub(crate) fn verify_enrollment(&mut self, secret: String) -> Result<(), StoreError> {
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
        self.save_enrollment(Enrollment {
            verification_code: self.enrollment.verification_code.clone(),
            server_secret: Some(secret),
            submitted: true,
        })
    }

    fn save_enrollment(&mut self, enrollment: Enrollment) -> Result<(), StoreError> {
        let bytes = serde_json::to_vec(&enrollment).map_err(|_| StoreError::WriteFailed)?;
        replace(&self.data_dir, ENROLLMENT_FILE, &bytes)?;
        self.enrollment = enrollment;
        Ok(())
    }

    pub fn admin(&self) -> AdminConfig {
        self.admin
    }

    /// Writers use exclusive access so each update validates and commits
    /// against the latest configuration in this store.
    pub fn patch_admin(&mut self, json: &[u8]) -> Result<AdminConfig, StoreError> {
        let patch = parse_patch(json)?;
        if patch.is_empty() {
            return Ok(self.admin);
        }

        let admin = apply(self.admin, &patch)?;
        let mut overrides = self.overrides.clone();
        overrides.extend(patch);
        let bytes = serde_json::to_vec(&overrides).map_err(|_| StoreError::WriteFailed)?;
        replace(&self.data_dir, ADMIN_CONFIG_FILE, &bytes)?;
        self.overrides = overrides;
        self.admin = admin;
        Ok(admin)
    }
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

fn read(path: &Path) -> Result<Option<Vec<u8>>, StoreError> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(StoreError::ReadFailed),
    };
    if !file
        .metadata()
        .map_err(|_| StoreError::ReadFailed)?
        .is_file()
    {
        return Err(StoreError::ReadFailed);
    }
    let mut bytes = Vec::new();
    file.take((MAX_CONFIG_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| StoreError::ReadFailed)?;
    if bytes.len() > MAX_CONFIG_BYTES {
        return Err(StoreError::ReadFailed);
    }
    Ok(Some(bytes))
}

fn replace(directory: &Path, name: &str, bytes: &[u8]) -> Result<(), StoreError> {
    fs::create_dir_all(directory).map_err(|_| StoreError::WriteFailed)?;
    let mut temporary = NamedTempFile::new_in(directory).map_err(|_| StoreError::WriteFailed)?;
    temporary
        .write_all(bytes)
        .map_err(|_| StoreError::WriteFailed)?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|_| StoreError::WriteFailed)?;

    #[cfg(unix)]
    let parent = File::open(directory).map_err(|_| StoreError::WriteFailed)?;

    temporary
        .persist(directory.join(name))
        .map_err(|_| StoreError::WriteFailed)?;

    // Rename has committed the new state. Keep memory consistent with the
    // visible file even if the filesystem cannot sync the directory entry.
    #[cfg(unix)]
    let _ = parent.sync_all();

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abandon_runtime_credentials_clears_secret_and_submitted() {
        let directory = tempfile::tempdir().expect("create test state directory");
        let mut store =
            ConfigStore::open(directory.path(), AdminConfig::default()).expect("open store");
        let code = store.prepare_enrollment().expect("persist verification code");
        let secret = "C".repeat(43);
        store.verify_enrollment(secret.clone()).expect("verify");
        assert_eq!(store.server_secret(), Some(secret.as_str()));
        assert!(store.enrollment_submitted());

        store
            .abandon_runtime_credentials()
            .expect("abandon runtime credentials");
        assert!(store.server_secret().is_none());
        assert!(!store.enrollment_submitted());
        assert_eq!(store.verification_code(), Some(code.as_str()));

        let reopened =
            ConfigStore::open(directory.path(), AdminConfig::default()).expect("reopen store");
        assert!(reopened.server_secret().is_none());
        assert!(!reopened.enrollment_submitted());
        assert_eq!(reopened.verification_code(), Some(code.as_str()));
    }

    #[test]
    fn abandon_runtime_credentials_without_secret_is_no_op() {
        let directory = tempfile::tempdir().expect("create test state directory");
        let mut store =
            ConfigStore::open(directory.path(), AdminConfig::default()).expect("open store");
        let code = store.prepare_enrollment().expect("persist verification code");
        store.abandon_runtime_credentials().expect("no-op abandon");
        assert_eq!(store.verification_code(), Some(code.as_str()));
    }
}
