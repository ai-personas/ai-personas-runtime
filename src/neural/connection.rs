//! Change the credential source of a saved workspace without changing its work.
use super::{
    failure, platform_key, protocol::Persona, runner::{AuthRoute, Config, RunnerLock},
    store::{self, Store}, Result,
};
use crate::provider::{AccessMode, CredentialReference};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const DEFAULT_OPENAI_MODEL: &str = "gpt-5.4";
const DEFAULT_OPENROUTER_MODEL: &str = "openai/gpt-5.4";
const DEFAULT_CODEX_EFFORT: &str = "medium";

pub(super) enum Route {
    Codex(AuthRoute),
    PlatformKeyFile(PathBuf),
    OpenRouterKeyFile(PathBuf),
    LocalLlm {
        config: crate::local_llm::WorkspaceLocalLlmConfig,
        model: Option<String>,
    },
}

fn is_hf_model_slug(model: &str) -> bool {
    let trimmed = model.trim();
    trimmed.len() >= 3 && trimmed.as_bytes()[..3].eq_ignore_ascii_case(b"hf/")
}

fn looks_like_cloud_model_slug(model: &str) -> bool {
    let trimmed = model.trim();
    if trimmed.is_empty() {
        return true;
    }
    if is_hf_model_slug(trimmed) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("gpt-")
        || lower.starts_with("chatgpt-")
        || lower.starts_with("codex-")
        || lower == "o1"
        || lower.starts_with("o1-")
        || lower == "o3"
        || lower.starts_with("o3-")
        || lower == "o4"
        || lower.starts_with("o4-")
        || lower.starts_with("claude-")
        || lower.starts_with("gemini-")
        || lower.starts_with("openai/")
        || lower.starts_with("anthropic/")
        || lower.starts_with("google/")
        || lower.starts_with("deepseek/")
        || lower.starts_with("x-ai/")
        || lower.starts_with("mistralai/")
        || lower.starts_with("meta-llama/")
        || lower.starts_with("qwen/")
        || lower.starts_with("cohere/")
        || lower.starts_with("openrouter/")
}

fn default_cloud_model(mode: AccessMode) -> Option<&'static str> {
    match mode {
        AccessMode::ChatgptOAuth | AccessMode::PlatformApiKey => Some(DEFAULT_OPENAI_MODEL),
        AccessMode::OpenRouterApiKey => Some(DEFAULT_OPENROUTER_MODEL),
        _ => None,
    }
}

fn resolve_target_model<'a>(
    target_mode: AccessMode,
    previous_mode: AccessMode,
    current_model: &'a str,
    override_model: Option<&'a str>,
    live_local_model: Option<&'a str>,
) -> &'a str {
    if let Some(explicit) = override_model {
        return explicit;
    }
    let trimmed = current_model.trim();
    if target_mode == AccessMode::LocalLlm {
        if let Some(live) = live_local_model {
            if previous_mode != AccessMode::LocalLlm || looks_like_cloud_model_slug(trimmed) {
                return live;
            }
        }
        return trimmed;
    }
    if previous_mode == AccessMode::LocalLlm && (trimmed.is_empty() || is_hf_model_slug(trimmed)) {
        if let Some(default_model) = default_cloud_model(target_mode) {
            return default_model;
        }
    }
    trimmed
}

fn resolve_target_effort<'a>(target_mode: AccessMode, current_effort: &'a str) -> &'a str {
    match target_mode {
        AccessMode::LocalLlm => "default",
        AccessMode::ChatgptOAuth => {
            let trimmed = current_effort.trim();
            if trimmed.is_empty() || trimmed == "default" {
                DEFAULT_CODEX_EFFORT
            } else {
                trimmed
            }
        }
        _ => current_effort.trim(),
    }
}

fn settled(db: &Connection) -> Result<()> {
    let outstanding: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM invocations WHERE state IN
         ('prepared','dispatched','responded','probe_prepared','probe_dispatched'))
         OR EXISTS(SELECT 1 FROM outbox WHERE state IN ('pending','dispatched'))",
        [], |r| r.get(0),
    )?;
    if outstanding {
        return Err(failure("The previous run has unsettled work. Settle it before switching connections."));
    }
    Ok(())
}

pub(super) async fn change(root: &Path, operator: &str, route: Route) -> Result<Value> {
    let (root, operator) = (root.to_owned(), operator.to_owned());
    tokio::task::spawn_blocking(move || bind(&root, &operator, route)).await?
}

fn bind(root: &Path, operator: &str, route: Route) -> Result<Value> {
    let mut store = Store::open(root)?;
    let _owner = RunnerLock::acquire(&store.root)?;
    settled(&store.db)?;
    let prior = store::required(&store.db, "config", "runtime")?;
    let mut cfg: Config = serde_json::from_value(prior.body)?;
    let first = store::list(&store.db, "persona")?.into_iter().next()
        .ok_or_else(|| failure("This workspace has no personas"))?;
    let first: Persona = serde_json::from_value(first.body)?;
    let (first_mode, model, effort) = (
        first.provider.mode,
        &first.provider.model,
        &first.provider.effort,
    );
    // Resolve and bind the chosen credential once. The database only receives
    // its route and account-bound settings, never key bytes or an OAuth bearer.
    let mut override_model: Option<String> = None;
    let mut live_local_model: Option<String> = None;
    let (name, auth_route, key_file, openrouter_file, local_llm, bound) = match route {
        Route::Codex(route) => {
            let route = route.canonical()?;
            let selected_model = resolve_target_model(
                AccessMode::ChatgptOAuth,
                first_mode,
                model,
                None,
                None,
            );
            let selected_effort = resolve_target_effort(AccessMode::ChatgptOAuth, effort);
            let bound = route.settings(selected_model, selected_effort)?;
            ("codex_oauth", Some(route), None, None, None, bound)
        }
        Route::PlatformKeyFile(path) => {
            let path = platform_key::canonical(&path, &cfg.working_directory)?;
            let selected_model = resolve_target_model(
                AccessMode::PlatformApiKey,
                first_mode,
                model,
                None,
                None,
            );
            let selected_effort = resolve_target_effort(AccessMode::PlatformApiKey, effort);
            let bound = platform_key::settings(&path, selected_model, selected_effort)?;
            ("platform_key_file", None, Some(path), None, None, bound)
        }
        Route::OpenRouterKeyFile(path) => {
            let path = platform_key::canonical(&path, &cfg.working_directory)?;
            let selected_model = resolve_target_model(
                AccessMode::OpenRouterApiKey,
                first_mode,
                model,
                None,
                None,
            );
            let selected_effort = resolve_target_effort(AccessMode::OpenRouterApiKey, effort);
            let bound = platform_key::settings_for_mode(
                AccessMode::OpenRouterApiKey,
                &path,
                selected_model,
                selected_effort,
            )?;
            ("openrouter_key_file", None, None, Some(path), None, bound)
        }
        Route::LocalLlm { mut config, model: chosen_model } => {
            config.normalize();
            config.endpoint_base =
                crate::local_llm::normalize_loopback_endpoint_base(&config.endpoint_base)
                    .map_err(failure)?;
            override_model = chosen_model
                .map(|m| m.trim().to_owned())
                .filter(|s| !s.is_empty());
            if override_model.is_none() {
                live_local_model = crate::local_llm::load_live_server_state()
                    .filter(|s| {
                        crate::local_llm::endpoint_matches_managed(s, &config.endpoint_base)
                    })
                    .map(|s| s.model_id)
                    .map(|m| m.trim().to_owned())
                    .filter(|m| !m.is_empty());
            }
            let selected_model = resolve_target_model(
                AccessMode::LocalLlm,
                first_mode,
                model,
                override_model.as_deref(),
                live_local_model.as_deref(),
            );
            let bound = crate::provider::DirectSettings::local_llm(
                &config.endpoint_base,
                selected_model,
                "default",
            )?;
            ("local_llm", None, None, None, Some(config), bound)
        }
    };
    let same_config = cfg.auth_route == auth_route
        && cfg.platform_key_file == key_file
        && cfg.openrouter_key_file == openrouter_file
        && cfg.local_llm == local_llm;
    let same_local_endpoint = match (&cfg.local_llm, &local_llm) {
        (Some(prev), Some(next)) => {
            crate::local_llm::normalize_loopback_endpoint_base(&prev.endpoint_base)
                .ok()
                .as_deref()
                == Some(next.endpoint_base.as_str())
                || prev.endpoint_base == next.endpoint_base
        }
        (None, None) => true,
        _ => false,
    };
    let same_provider_route = cfg.auth_route == auth_route
        && cfg.platform_key_file == key_file
        && cfg.openrouter_key_file == openrouter_file
        && same_local_endpoint;
    cfg.auth_route = auth_route;
    cfg.platform_key_file = key_file;
    cfg.openrouter_key_file = openrouter_file;
    cfg.local_llm = local_llm;
    store.transaction(|db| {
        settled(db)?;
        let config = if same_config { prior.reference.clone() } else {
            store::write(db, "config", "runtime", prior.reference.revision, &cfg, None)?
        };
        let mut changes = Vec::new();
        for record in store::list(db, "persona")? {
            let mut p: Persona = serde_json::from_value(record.body)?;
            let previous_mode = p.provider.mode;
            let target_model = resolve_target_model(
                bound.mode,
                previous_mode,
                &p.provider.model,
                override_model.as_deref(),
                live_local_model.as_deref(),
            );
            let target_effort = resolve_target_effort(bound.mode, &p.provider.effort);
            let next = bound.selection(target_model, target_effort)?;
            // An OAuth expiry refresh alone is not a new connection. A different
            // API key in the same file, however, has a different account binding.
            let same_source = match (&p.provider.credentials, &next.credentials) {
                (CredentialReference::EphemeralAuthOnly { grant: a, .. },
                 CredentialReference::EphemeralAuthOnly { grant: b, .. }) => a == b,
                (CredentialReference::ApiKey { key_env: a, account_env: b },
                 CredentialReference::ApiKey { key_env: c, account_env: d }) => a == c && b == d,
                _ => false,
            };
            if same_provider_route && previous_mode == next.mode
                && p.provider.model == next.model
                && p.provider.effort == next.effort
                && p.provider.max_output_tokens == next.max_output_tokens
                && p.provider.endpoint_url == next.endpoint_url
                && same_source && p.provider.evidence.account_env == next.evidence.account_env
                && p.provider.evidence.account_sha256 == next.evidence.account_sha256 {
                continue;
            }
            p.provider = next;
            let source = record.reference;
            let new = store::write(db, "persona", &source.id, source.revision, &p, None)?;
            changes.push(json!({"persona":p.id,"from":source.handle(),"to":new.handle(),
                "previous_mode":previous_mode,"model":p.provider.model,"effort":p.provider.effort}));
        }
        let result = json!({"workspace_connection":name,"mode":bound.mode,
            "transport_profile":bound.evidence.transport_profile,"prior_config":prior.reference.handle(),
            "config":config.handle(),"operator":operator,"personas_changed":changes,
            "changed":!same_config || !changes.is_empty(),"inference_started":false});
        if result["changed"] == true {
            store::event(db, "", operator, operator, "workspace_connection_changed", &result, None)?;
        }
        Ok(result)
    })
}
