use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde::Deserializer;
use serde::de::{Error, MapAccess, Visitor};
use serde_json::{Map, Value};
use tempfile::NamedTempFile;

use super::AdminConfig;

const ADMIN_CONFIG_FILE: &str = "admin_config.json";
const SERVER_ID_FILE: &str = "server_id";
const ADMISSION_FILE: &str = "admission_paused";
const MAX_CONFIG_BYTES: usize = 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum StoreError {
    InvalidPatch,
    UnknownAdminKey,
    InvalidAdminValue,
    InvalidServerId,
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
            Self::InvalidServerId => "Invalid Matchmaking server_id.",
            Self::ReadFailed => "Could not read Relay state from DATA_DIR.",
            Self::WriteFailed => "Could not save Relay state to DATA_DIR.",
        })
    }
}

impl std::error::Error for StoreError {}

pub struct ConfigStore {
    data_dir: PathBuf,
    admin: AdminConfig,
    overrides: Map<String, Value>,
    server_id: Option<String>,
    admission_paused: bool,
    admission_revision: u64,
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
        let server_id = read(&data_dir.join(SERVER_ID_FILE))?
            .map(|bytes| {
                let id = String::from_utf8(bytes).map_err(|_| StoreError::InvalidServerId)?;
                validate_server_id(&id)?;
                Ok(id)
            })
            .transpose()?;
        let admission_paused = match read(&data_dir.join(ADMISSION_FILE))?.as_deref() {
            None | Some(b"false") => false,
            Some(b"true") => true,
            Some(_) => return Err(StoreError::ReadFailed),
        };
        Ok(Self {
            data_dir: data_dir.to_owned(),
            admin,
            overrides,
            server_id,
            admission_paused,
            admission_revision: 0,
        })
    }

    pub(crate) fn admission(&self) -> (bool, u64) {
        (self.admission_paused, self.admission_revision)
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
        self.admission_revision = self.admission_revision.wrapping_add(1);
        Ok(())
    }

    pub fn admin(&self) -> AdminConfig {
        self.admin
    }

    pub fn server_id(&self) -> Option<&str> {
        self.server_id.as_deref()
    }

    pub fn save_server_id(&mut self, server_id: &str) -> Result<(), StoreError> {
        validate_server_id(server_id)?;
        replace(&self.data_dir, SERVER_ID_FILE, server_id.as_bytes())?;
        self.server_id = Some(server_id.to_owned());
        Ok(())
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

fn validate_server_id(id: &str) -> Result<(), StoreError> {
    if id.is_empty()
        || id.len() > MAX_CONFIG_BYTES
        || id.trim() != id
        || id.chars().any(char::is_control)
    {
        return Err(StoreError::InvalidServerId);
    }
    Ok(())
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
