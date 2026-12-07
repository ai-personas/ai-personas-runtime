//! An operator-selected private API key file (OpenAI or OpenRouter).
//! Secrets never enter the SQLite store, the workspace environment, or persona requests.
use super::{failure, Result};
use crate::provider::{
    self, AccessMode, CredentialReference, CredentialSource, Failure, Secret, SecretReference,
};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
};

fn mode_constants(mode: AccessMode) -> Result<(&'static str, &'static str, &'static str, &'static str, &'static str)> {
    match mode {
        AccessMode::PlatformApiKey => Ok((
            "PERSONAS_OPENAI_API_KEY",
            "PERSONAS_OPENAI_BINDING",
            "open_ai",
            "studio-openai-key",
            "OpenAI",
        )),
        AccessMode::OpenRouterApiKey => Ok((
            "PERSONAS_OPENROUTER_API_KEY",
            "PERSONAS_OPENROUTER_BINDING",
            "open_router",
            "studio-openrouter-key",
            "OpenRouter",
        )),
        _ => Err(failure("Unsupported API key provider mode")),
    }
}

pub(super) fn canonical(path: &Path, working_directory: &Path) -> Result<PathBuf> {
    let path = path.canonicalize()?;
    if path.starts_with(working_directory.canonicalize()?) {
        return Err(failure("Keep the private key file outside the shared working directory"));
    }
    Ok(path)
}

/// Write a single API key atomically to a private file with 0600 permissions
/// (creating parent directories with 0700 if needed).
pub fn save_private_key(path: &Path, key: &str) -> Result<PathBuf> {
    let key = key.trim();
    if key.is_empty() || !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(failure("Enter a nonempty API key without spaces"));
    }
    let parent = path
        .parent()
        .ok_or_else(|| failure("Choose a valid path for the private key file"))?;
    crate::platform::create_private_dir_all(parent)?;
    let tmp = parent.join(format!(
        ".key-tmp-{}-{}",
        std::process::id(),
        super::now()
    ));
    let mut options = std::fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options.open(&tmp)?;
    file.write_all(key.as_bytes())?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    drop(file);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(path.canonicalize()?)
}

pub(super) struct FileSource {
    pub path: PathBuf,
    pub mode: AccessMode,
}

impl FileSource {
    pub fn for_mode(path: PathBuf, mode: AccessMode) -> Self {
        Self { path, mode }
    }

    fn key(&self) -> Result<String> {
        let (_, _, json_field, _, label) = mode_constants(self.mode)?;
        #[cfg(not(unix))]
        {
            let link_meta = std::fs::symlink_metadata(&self.path)?;
            if crate::platform::is_reparse_or_symlink(&link_meta) || !link_meta.is_file() {
                return Err(failure("Choose a regular private key file"));
            }
        }
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let mut file = options.open(&self.path)?;
        let meta = file.metadata()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if !meta.is_file()
                || meta.uid() != unsafe { libc::geteuid() }
                || meta.mode() & 0o077 != 0
            {
                return Err(failure(
                    "Choose a private key file owned by your account (permissions 0600)",
                ));
            }
        }
        #[cfg(not(unix))]
        if !meta.is_file() {
            return Err(failure("Choose a regular private key file"));
        }
        let mut raw = String::new();
        file.read_to_string(&mut raw)?;
        let value = raw.trim();
        let key = if value.starts_with('{') {
            let data: serde_json::Value =
                serde_json::from_str(value).map_err(|_| failure("Invalid private key file"))?;
            data["keys"][json_field]
                .as_str()
                .ok_or_else(|| failure(format!("No {label} key in this credential file")))?
                .to_owned()
        } else {
            value.to_owned()
        };
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(failure(format!("Invalid {label} key file")));
        }
        Ok(key)
    }
}

pub fn read_key_for_mode(mode: AccessMode, path: &Path) -> Result<String> {
    FileSource::for_mode(path.into(), mode).key()
}

fn binding(prefix: &str, key: &str) -> String {
    format!("{prefix}:{}", crate::store::sha256_bytes(key.as_bytes()))
}

impl CredentialSource for FileSource {
    fn load(
        &self,
        reference: &CredentialReference,
        evidence_account: &SecretReference,
    ) -> std::result::Result<provider::CredentialBundle, Failure> {
        let (key_name, binding_name, _, prefix, _) =
            mode_constants(self.mode).map_err(|_| Failure::Configuration)?;
        match reference {
            CredentialReference::ApiKey {
                key_env,
                account_env,
            } if key_env.env == key_name
                && account_env.env == binding_name
                && evidence_account.env == binding_name =>
            {
                ()
            }
            _ => return Err(Failure::Configuration),
        }
        let key = self.key().map_err(|_| Failure::CredentialMissing)?;
        let account = binding(prefix, &key);
        Ok(provider::CredentialBundle {
            credential: provider::Credential::ApiKey {
                key: Secret::new(key),
                account: Secret::new(account.clone()),
            },
            evidence_account: Secret::new(account),
        })
    }
}

pub(super) fn settings_for_mode(
    mode: AccessMode,
    path: &Path,
    model: &str,
    effort: &str,
) -> Result<provider::DirectSettings> {
    let (key_name, binding_name, _, prefix, _) = mode_constants(mode)?;
    let key = FileSource::for_mode(path.into(), mode).key()?;
    let account = SecretReference {
        env: binding_name.into(),
    };
    let settings = provider::DirectSettings {
        max_output_tokens: None,
        endpoint_url: None,
        mode,
        model: model.into(),
        effort: effort.into(),
        credentials: CredentialReference::ApiKey {
            key_env: SecretReference {
                env: key_name.into(),
            },
            account_env: account.clone(),
        },
        evidence: provider::CapabilityEvidence {
            mode,
            model: model.into(),
            efforts: Default::default(),
            account_env: provider::AccountBindingReference::Environment(account),
            account_sha256: crate::store::sha256_bytes(binding(prefix, &key).as_bytes()),
            transport_profile: mode.profile().into(),
            catalog_evidence_sha256: None,
            structured_output_evidence_sha256: None,
        },
    };
    settings.validate()?;
    Ok(settings)
}

pub(super) fn settings(path: &Path, model: &str, effort: &str) -> Result<provider::DirectSettings> {
    settings_for_mode(AccessMode::PlatformApiKey, path, model, effort)
}
