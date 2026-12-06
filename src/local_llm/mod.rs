//! Local LLM hardware detection, Hugging Face GGUF model catalog & tok/s
//! recommendation engine, automatic `llama-server` setup, and managed loopback runtime.
pub mod benchmarks;
pub mod catalog;
pub mod hardware;
pub mod runtime;

use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, path::PathBuf};

pub use benchmarks::{
    builtin_community_benchmarks, custom_benchmarks_path, infer_tps_from_community_benchmarks,
    load_community_benchmarks, BenchmarkAnchor, CommunityTpsInference, HardwareBenchmarkProfile,
};
pub use catalog::{
    curated_catalog, find_curated_model, inspect_huggingface_repo, rank_models_for_hardware,
    search_huggingface_gguf, BenchmarkStore, LocalModelSpec, RankedLocalModel,
};
pub use hardware::{
    AcceleratorKind, DetectedGpu, ExecutionFit, LocalHardwareProfile, ModelHardwareEstimate,
};
pub use runtime::{
    chat_completions_url_from_base, default_endpoint_base, endpoint_matches_managed,
    ensure_llama_server, ensure_model_running, find_installed_llama_server,
    load_live_server_state, load_server_state, normalize_loopback_endpoint_base,
    probe_llama_gpu_devices, probe_server, probe_server_blocking, pull_model,
    resolve_local_api_key, stop_managed_server, LocalServerStatus, ManagedServerState,
    PullProgress, ResolvedLocalApiKey, DEFAULT_FALLBACK_LOCAL_API_KEY, DEFAULT_LOCAL_LLM_PORT,
    LOCAL_LLM_API_KEY_ENV,
};

/// Workspace-level Local LLM configuration stored in `config:runtime`.
/// Contains NO secrets — only loopback endpoint, model provenance, and explicit
/// persona API permission policy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceLocalLlmConfig {
    /// Loopback OpenAI-compatible base URL (e.g. `http://127.0.0.1:18080/v1`).
    pub endpoint_base: String,
    /// Hugging Face repository ID if pulled via the managed HF catalog (optional for custom local servers).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hf_repo: Option<String>,
    /// Exact `.gguf` file within `hf_repo` if managed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hf_file: Option<String>,
    /// Whether personas in this workspace are allowed to use the Local LLM API
    /// (both for inference calls and, when permitted, from workspace commands/tools).
    #[serde(default = "default_true")]
    pub allow_persona_api: bool,
    /// Optional explicit persona ID allowlist. Empty = all personas in the workspace
    /// are permitted when `allow_persona_api` is true.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_personas: Vec<String>,
}

fn default_true() -> bool {
    true
}

impl WorkspaceLocalLlmConfig {
    pub fn normalize(&mut self) {
        self.endpoint_base = self.endpoint_base.trim().to_owned();
        let mut seen = BTreeSet::new();
        let mut normalized = Vec::with_capacity(self.allowed_personas.len());
        for entry in self.allowed_personas.drain(..) {
            let clean = entry.trim().to_ascii_lowercase();
            if !clean.is_empty() && seen.insert(clean.clone()) {
                normalized.push(clean);
            }
        }
        self.allowed_personas = normalized;
    }

    pub fn persona_allowed(&self, persona_id: &str) -> bool {
        if !self.allow_persona_api {
            return false;
        }
        let actor = persona_id.trim();
        let mut has_any = false;
        for entry in &self.allowed_personas {
            let allowed = entry.trim();
            if allowed.is_empty() {
                continue;
            }
            has_any = true;
            if allowed == "*" || (!actor.is_empty() && allowed.eq_ignore_ascii_case(actor)) {
                return true;
            }
        }
        !has_any
    }

    pub fn chat_completions_url(&self) -> String {
        chat_completions_url_from_base(&self.endpoint_base)
    }
}

#[cfg(target_os = "windows")]
fn windows_local_app_data_base() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("APPDATA")
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .filter(|s| !s.is_empty())
                .map(|p| PathBuf::from(p).join("AppData").join("Local"))
        })
}

pub fn data_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("XDG_DATA_HOME")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(windows_local_app_data_base)
            .map(|b| b.join("ai-personas").join("local-llm"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::env::var_os("XDG_DATA_HOME")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .filter(|s| !s.is_empty())
                    .map(|h| PathBuf::from(h).join(".local").join("share"))
            })
            .map(|b| b.join("ai-personas").join("local-llm"))
    }
}

pub fn state_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("XDG_STATE_HOME")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(windows_local_app_data_base)
            .map(|b| b.join("ai-personas").join("local-llm"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::env::var_os("XDG_STATE_HOME")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .filter(|s| !s.is_empty())
                    .map(|h| PathBuf::from(h).join(".local").join("state"))
            })
            .map(|b| b.join("ai-personas").join("local-llm"))
    }
}

pub fn bin_dir() -> Option<PathBuf> {
    data_dir().map(|d| d.join("bin"))
}

pub fn models_dir() -> Option<PathBuf> {
    data_dir().map(|d| d.join("models"))
}
