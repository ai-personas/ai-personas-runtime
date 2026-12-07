//! Declarative sandboxed external renderer plugins, built-in host tool adapters,
//! and the universal paged `HexFallbackRenderer`.
//!
//! User plugin manifests are discovered from `$PERSONAS_RENDERERS_DIR`,
//! `$XDG_CONFIG_HOME/personas-studio/renderers`, and
//! `<home>/.config/personas-studio/renderers`. Workspace plugins from
//! `$PERSONAS_WORKSPACE_RENDERERS_DIR` or explicit `<workspace_root>/.personas/renderers`
//! are never auto-executed without explicit user trust (keyed by canonical path +
//! manifest SHA-256). Each plugin executes inside an isolated temporary directory
//! with a clean cross-platform environment, Linux seccomp-BPF arch verification +
//! network denial, its own process group, `O_NOFOLLOW` output reads, and a hard
//! timeout/cancel kill.

use super::{
    decode_text_bytes,
    visual::{self, ImageBackdrop, ImageCanvasState},
    FileProbe, FileRenderer, MetadataChip, RenderInput, RenderProfile, RenderedView,
    RendererDescriptor, RendererGroup, RendererRegistry, ShellAction, ViewCapabilities,
    ViewCommand,
};
use crate::desktop::{data_view, design, document, html_view, page_view, theme};
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Stroke};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, Cursor, Read};
#[cfg(unix)]
use std::os::unix::fs::FileExt;
#[cfg(target_os = "linux")]
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex, OnceLock, RwLock,
};
use std::time::{Duration, Instant, SystemTime};

const MAX_MANIFEST_BYTES: u64 = 256 * 1024;
const MAX_DEFAULT_PLUGIN_PRIORITY: i16 = 70;
const MAX_RASTER_DIM: u32 = 16_384;
const MAX_RASTER_ALLOC_BYTES: u64 = 256 * 1024 * 1024;
const DEFAULT_PLUGIN_MAX_INPUT_BYTES: u64 = 32 * 1024 * 1024;
const MAX_VIDEO_INPUT_BYTES: u64 = 512 * 1024 * 1024;
const MAX_VIDEO_STAGED_BYTES: u64 = 256 * 1024 * 1024;
const MAX_PLUGIN_OUTPUT_BYTES: u64 = 32 * 1024 * 1024;
const MAX_PLUGIN_DIAGNOSTIC_BYTES: usize = 16 * 1024;
const MAX_RASTER_PIXELS: u64 = 64 * 1024 * 1024;
const HEX_PAGE_BYTES: u64 = 1024;
const FFMPEG_SHEET_CACHE_CAP: usize = 6;
const FFMPEG_MEM_HASH_CAP: usize = 16 * 1024 * 1024;
const PATH_CACHE_MAX_ENTRIES: usize = 128;
const HEX_UPPER: &[u8; 16] = b"0123456789ABCDEF";

static NEXT_VIDEO_TEX_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_PLUGIN_TEX_ID: AtomicU64 = AtomicU64::new(1);

/// Non-secret library/runtime/data path environment variables allowed to pass
/// through into sandboxed plugins when requested via `env_passthrough`.
const ALLOWED_ENV_PASSTHROUGH: &[&str] = &[
    "LD_LIBRARY_PATH",
    "DYLD_LIBRARY_PATH",
    "DYLD_FALLBACK_LIBRARY_PATH",
    "PYTHONPATH",
    "PYTHONHOME",
    "NODE_PATH",
    "RUBYLIB",
    "PERL5LIB",
    "LUA_PATH",
    "LUA_CPATH",
    "CLASSPATH",
    "PKG_CONFIG_PATH",
    "XDG_DATA_DIRS",
    "XDG_CONFIG_DIRS",
    "FONTCONFIG_PATH",
    "FONTCONFIG_FILE",
    "GI_TYPELIB_PATH",
    "GSETTINGS_SCHEMA_DIR",
    "GTK_PATH",
    "GTK_THEME",
    "QT_PLUGIN_PATH",
    "QT_QPA_PLATFORM",
    "QT_QPA_PLATFORM_PLUGIN_PATH",
    "QML2_IMPORT_PATH",
    "GS_LIB",
    "MAGICK_HOME",
    "MAGICK_CONFIGURE_PATH",
    "TEXMFHOME",
    "TEXINPUTS",
    "BIBINPUTS",
    "BSTINPUTS",
    "KICAD_SYMBOL_DIR",
    "KICAD_FOOTPRINT_DIR",
    "KICAD6_SYMBOL_DIR",
    "KICAD7_SYMBOL_DIR",
    "KICAD8_SYMBOL_DIR",
    "KICAD9_SYMBOL_DIR",
    "OPENSCADPATH",
    "FREECAD_USER_HOME",
    "BLENDER_SYSTEM_SCRIPTS",
    "BLENDER_USER_SCRIPTS",
    "NO_COLOR",
    "TZ",
];

fn is_allowed_env_passthrough(name: &str) -> bool {
    ALLOWED_ENV_PASSTHROUGH.contains(&name)
}

thread_local! {
    static PLUGIN_DELEGATE_DEPTH: Cell<u32> = const { Cell::new(0) };
    static ACTIVE_PLUGIN_CANCEL: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
}

pub(crate) fn with_active_cancel<T>(cancel: Arc<AtomicBool>, f: impl FnOnce() -> T) -> T {
    struct CancelGuard(Option<Arc<AtomicBool>>);
    impl Drop for CancelGuard {
        fn drop(&mut self) {
            ACTIVE_PLUGIN_CANCEL.with(|slot| {
                *slot.borrow_mut() = self.0.take();
            });
        }
    }
    let prev = ACTIVE_PLUGIN_CANCEL.with(|slot| slot.borrow_mut().replace(cancel));
    let _guard = CancelGuard(prev);
    f()
}

fn is_active_plugin_cancelled() -> bool {
    ACTIVE_PLUGIN_CANCEL.with(|slot| {
        slot.borrow()
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    })
}

fn plugin_image_limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_RASTER_DIM);
    limits.max_image_height = Some(MAX_RASTER_DIM);
    limits.max_alloc = Some(MAX_RASTER_ALLOC_BYTES);
    limits
}

struct DelegateDepthGuard;

impl DelegateDepthGuard {
    fn enter() -> Self {
        PLUGIN_DELEGATE_DEPTH.with(|d| d.set(d.get().saturating_add(1)));
        Self
    }
}

impl Drop for DelegateDepthGuard {
    fn drop(&mut self) {
        PLUGIN_DELEGATE_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

fn default_priority() -> i16 {
    60
}

fn default_timeout_secs() -> u64 {
    15
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginOutputKind {
    #[serde(alias = "Text", alias = "TEXT")]
    Text,
    #[serde(alias = "Markdown", alias = "MARKDOWN", alias = "md")]
    Markdown,
    #[serde(alias = "Html", alias = "HTML", alias = "htm")]
    Html,
    #[serde(alias = "Json", alias = "JSON")]
    Json,
    #[serde(alias = "Svg", alias = "SVG")]
    Svg,
    #[serde(alias = "Png", alias = "PNG")]
    Png,
}

impl PluginOutputKind {
    fn output_filename(self) -> &'static str {
        match self {
            Self::Text => "output.txt",
            Self::Markdown => "output.md",
            Self::Html => "output.html",
            Self::Json => "output.json",
            Self::Svg => "output.svg",
            Self::Png => "output.png",
        }
    }

    fn mime(self) -> &'static str {
        match self {
            Self::Text => "text/plain",
            Self::Markdown => "text/markdown",
            Self::Html => "text/html",
            Self::Json => "application/json",
            Self::Svg => "image/svg+xml",
            Self::Png => "image/png",
        }
    }

    fn renderer_group(self) -> RendererGroup {
        match self {
            Self::Text => RendererGroup::Source,
            Self::Markdown | Self::Html => RendererGroup::Primary,
            Self::Json => RendererGroup::Structured,
            Self::Svg | Self::Png => RendererGroup::Visual,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Markdown => "Markdown",
            Self::Html => "HTML",
            Self::Json => "JSON",
            Self::Svg => "SVG",
            Self::Png => "PNG",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ExternalPluginManifest {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub extensions: Vec<String>,
    #[serde(default)]
    pub format_ids: Vec<String>,
    #[serde(default)]
    pub mime_prefixes: Vec<String>,
    #[serde(default = "default_priority")]
    pub priority: i16,
    pub command: Vec<String>,
    pub output_kind: PluginOutputKind,
    #[serde(default)]
    pub output_mime: Option<String>,
    #[serde(default)]
    pub requires_tool: Option<String>,
    #[serde(default)]
    pub env_passthrough: Vec<String>,
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u64,
    #[serde(default)]
    pub max_bytes: Option<u64>,
    #[serde(default)]
    pub supports_inline: bool,
}

impl ExternalPluginManifest {
    pub fn validate(&self) -> Result<(), String> {
        let id = self.id.trim();
        if id.is_empty() {
            return Err("manifest `id` must be non-empty".into());
        }
        if id.starts_with("builtin.") {
            return Err(format!("manifest `id` `{id}` cannot use reserved `builtin.` prefix"));
        }
        if self.label.trim().is_empty() {
            return Err("manifest `label` must be non-empty".into());
        }
        if self.command.is_empty() || self.command[0].trim().is_empty() {
            return Err("manifest `command` must specify an executable".into());
        }
        if self.command.iter().any(|arg| arg.contains('\0')) {
            return Err("manifest `command` contains NUL byte".into());
        }
        if self
            .requires_tool
            .as_deref()
            .is_some_and(|tool| tool.contains('\0'))
        {
            return Err("manifest `requires_tool` contains NUL byte".into());
        }
        if self.env_passthrough.iter().any(|var| var.contains('\0')) {
            return Err("manifest `env_passthrough` contains NUL byte".into());
        }
        if self
            .output_mime
            .as_deref()
            .is_some_and(|mime| mime.contains('\0'))
        {
            return Err("manifest `output_mime` contains NUL byte".into());
        }
        if self.extensions.is_empty()
            && self.format_ids.is_empty()
            && self.mime_prefixes.is_empty()
        {
            return Err(
                "manifest must specify at least one of `extensions`, `format_ids`, or `mime_prefixes`"
                    .into(),
            );
        }
        Ok(())
    }
}

/// Workspace plugin manifest discovered on disk with its canonical path,
/// SHA-256 content digest, and explicit user trust status. Untrusted workspace
/// plugins are surfaced as disabled and never auto-executed.
#[derive(Clone, Debug)]
pub struct DiscoveredWorkspacePlugin {
    pub manifest: ExternalPluginManifest,
    pub canonical_path: PathBuf,
    pub sha256: String,
    pub trusted: bool,
}

fn trust_allowlist_file_path() -> Option<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return Some(
            PathBuf::from(xdg)
                .join("personas-studio")
                .join("trusted_workspace_renderers.json"),
        );
    }
    ai_personas::platform::home_dir().map(|home| {
        home.join(".config")
            .join("personas-studio")
            .join("trusted_workspace_renderers.json")
    })
}

fn load_trust_allowlist_from_disk() -> BTreeMap<PathBuf, String> {
    let Some(path) = trust_allowlist_file_path() else {
        return BTreeMap::new();
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return BTreeMap::new();
    };
    let Ok(raw) = serde_json::from_slice::<BTreeMap<String, String>>(&bytes) else {
        return BTreeMap::new();
    };
    let mut out = BTreeMap::new();
    for (k, v) in raw {
        let digest = v.trim().to_ascii_lowercase();
        if digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()) {
            out.insert(PathBuf::from(k), digest);
        }
    }
    out
}

fn workspace_plugin_trust_store() -> &'static RwLock<BTreeMap<PathBuf, String>> {
    static TRUSTED: OnceLock<RwLock<BTreeMap<PathBuf, String>>> = OnceLock::new();
    TRUSTED.get_or_init(|| RwLock::new(load_trust_allowlist_from_disk()))
}

fn persist_trust_allowlist(map: &BTreeMap<PathBuf, String>) -> Result<(), String> {
    let Some(path) = trust_allowlist_file_path() else {
        return Err("Could not determine user config directory for plugin trust allowlist.".into());
    };
    if let Some(parent) = path.parent() {
        ai_personas::platform::create_private_dir_all(parent)
            .map_err(|e| format!("Could not create plugin config directory: {e}"))?;
    }
    let serializable: BTreeMap<String, &str> = map
        .iter()
        .map(|(k, v)| (k.to_string_lossy().into_owned(), v.as_str()))
        .collect();
    let payload = serde_json::to_vec_pretty(&serializable)
        .map_err(|e| format!("Could not encode plugin trust allowlist: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, payload)
        .map_err(|e| format!("Could not write plugin trust allowlist: {e}"))?;
    std::fs::rename(&tmp, &path)
        .map_err(|e| format!("Could not persist plugin trust allowlist: {e}"))?;
    Ok(())
}

/// Returns `true` iff `(canonical_path, sha256)` is explicitly present in the
/// user's trusted workspace renderer allowlist.
pub fn is_workspace_plugin_trusted(canonical_path: &Path, sha256: &str) -> bool {
    let key = ai_personas::platform::canonicalize(canonical_path)
        .unwrap_or_else(|_| canonical_path.to_path_buf());
    let guard = workspace_plugin_trust_store()
        .read()
        .unwrap_or_else(|e| e.into_inner());
    guard
        .get(&key)
        .is_some_and(|expected| expected.eq_ignore_ascii_case(sha256))
}

/// Explicitly trust a workspace plugin manifest keyed by its canonical path and
/// SHA-256 digest, persisting the decision in the user config allowlist.
pub fn trust_workspace_plugin(canonical_path: &Path, sha256: &str) -> Result<(), String> {
    let digest = sha256.trim().to_ascii_lowercase();
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Workspace plugin trust requires a 64-character SHA-256 hex digest.".into());
    }
    let key = ai_personas::platform::canonicalize(canonical_path)
        .map_err(|e| format!("Could not canonicalize plugin manifest path: {e}"))?;
    let mut guard = workspace_plugin_trust_store()
        .write()
        .unwrap_or_else(|e| e.into_inner());
    guard.insert(key, digest);
    persist_trust_allowlist(&guard)
}

/// Revoke explicit trust for a previously trusted workspace plugin manifest.
pub fn revoke_workspace_plugin_trust(canonical_path: &Path) -> Result<(), String> {
    let key = ai_personas::platform::canonicalize(canonical_path)
        .unwrap_or_else(|_| canonical_path.to_path_buf());
    let mut guard = workspace_plugin_trust_store()
        .write()
        .unwrap_or_else(|e| e.into_inner());
    guard.remove(&key);
    persist_trust_allowlist(&guard)
}

/// Register the universal `HexFallbackRenderer`, optional host-tool adapters
/// (such as `ffmpeg` video contact sheets, resolved lazily on first video probe),
/// and all trusted discovered external plugins (whose `requires_tool` probes are
/// deferred until a matching file is scored so startup never blocks on `PATH` scans).
pub fn register_discovered(reg: &mut RendererRegistry) {
    reg.register(Arc::new(HexFallbackRenderer::new()));
    reg.register(Arc::new(FfmpegVideoContactSheetRenderer::lazy()));
    for manifest in discover_manifests() {
        reg.register(Arc::new(ExternalPluginRenderer::new(manifest)));
    }
}

/// Collect plugin manifest directories in precedence order:
/// 1. `$PERSONAS_WORKSPACE_RENDERERS_DIR` (workspace — trust-gated)
/// 2. `<workspace_root>/.personas/renderers` (if explicit `workspace_root` is provided — trust-gated)
/// 3. `$PERSONAS_RENDERERS_DIR` (user config)
/// 4. `$XDG_CONFIG_HOME/personas-studio/renderers` (user config)
/// 5. `<home>/.config/personas-studio/renderers` (user config)
///
/// Implicit `./.personas/renderers` relative to the process CWD is intentionally
/// never auto-discovered.
pub fn discover_plugin_dirs(workspace_root: Option<&Path>) -> Vec<PathBuf> {
    discover_plugin_dirs_tagged(workspace_root, false)
        .into_iter()
        .map(|(dir, _)| dir)
        .collect()
}

fn discover_plugin_dirs_tagged(
    workspace_root: Option<&Path>,
    skip_missing: bool,
) -> Vec<(PathBuf, bool)> {
    let mut candidates: Vec<(PathBuf, bool)> = Vec::with_capacity(5);
    if let Some(ws_env) = std::env::var_os("PERSONAS_WORKSPACE_RENDERERS_DIR") {
        if !ws_env.is_empty() {
            candidates.push((PathBuf::from(ws_env), true));
        }
    }
    if let Some(root) = workspace_root {
        candidates.push((root.join(".personas").join("renderers"), true));
    }
    if let Some(env_dir) = std::env::var_os("PERSONAS_RENDERERS_DIR") {
        if !env_dir.is_empty() {
            candidates.push((PathBuf::from(env_dir), false));
        }
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            candidates.push((
                PathBuf::from(xdg)
                    .join("personas-studio")
                    .join("renderers"),
                false,
            ));
        }
    }
    if let Some(home) = ai_personas::platform::home_dir() {
        candidates.push((
            home.join(".config")
                .join("personas-studio")
                .join("renderers"),
            false,
        ));
    }

    let mut seen: BTreeSet<PathBuf> = BTreeSet::new();
    let mut dirs: Vec<(PathBuf, bool)> = Vec::with_capacity(candidates.len());
    for (dir, is_workspace) in candidates {
        let key = match ai_personas::platform::canonicalize(&dir) {
            Ok(canon) => canon,
            Err(err) if skip_missing && err.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => dir.clone(),
        };
        if seen.insert(key) {
            dirs.push((dir, is_workspace));
        }
    }
    dirs
}

/// Discover active plugin manifests across trusted user directories and
/// explicitly trust-allowlisted workspace directories.
pub fn discover_manifests() -> Vec<ExternalPluginManifest> {
    discover_manifests_for_workspace(None)
}

/// Discover active plugin manifests including an explicit `workspace_root`'s
/// `.personas/renderers` directory. Workspace manifests are activated ONLY when
/// their `(canonical_path, sha256)` appears in the explicit user trust allowlist.
pub fn discover_manifests_for_workspace(
    workspace_root: Option<&Path>,
) -> Vec<ExternalPluginManifest> {
    let dirs = discover_plugin_dirs_tagged(workspace_root, true);
    let mut seen_ids: BTreeSet<String> = BTreeSet::new();
    let mut manifests: Vec<ExternalPluginManifest> = Vec::new();

    for (dir, is_workspace) in dirs {
        for (manifest, canon_path, sha256) in discover_manifests_with_digests_in(&dir) {
            if is_workspace && !is_workspace_plugin_trusted(&canon_path, &sha256) {
                eprintln!(
                    "personas-desktop: workspace renderer plugin `{}` ({}) is untrusted/disabled (sha256 {})",
                    manifest.id,
                    canon_path.display(),
                    &sha256[..12]
                );
                continue;
            }
            if seen_ids.insert(manifest.id.clone()) {
                manifests.push(manifest);
            }
        }
    }
    manifests
}

/// Surface workspace plugin manifests (both trusted and untrusted/disabled)
/// for user inspection and explicit trust opt-in without ever auto-executing them.
pub fn discover_workspace_plugins(workspace_root: Option<&Path>) -> Vec<DiscoveredWorkspacePlugin> {
    let dirs = discover_plugin_dirs_tagged(workspace_root, true);
    let mut seen_paths: BTreeSet<PathBuf> = BTreeSet::new();
    let mut out = Vec::new();
    for (dir, is_workspace) in dirs {
        if !is_workspace {
            continue;
        }
        for (manifest, canonical_path, sha256) in discover_manifests_with_digests_in(&dir) {
            if !seen_paths.insert(canonical_path.clone()) {
                continue;
            }
            let trusted = is_workspace_plugin_trusted(&canonical_path, &sha256);
            out.push(DiscoveredWorkspacePlugin {
                manifest,
                canonical_path,
                sha256,
                trusted,
            });
        }
    }
    out
}

/// Discover valid `*.json` renderer plugin manifests inside a single directory.
/// Missing directories are silently skipped; malformed files are logged cleanly.
pub fn discover_manifests_in(dir: &Path) -> Vec<ExternalPluginManifest> {
    discover_manifests_with_digests_in(dir)
        .into_iter()
        .map(|(manifest, _, _)| manifest)
        .collect()
}

fn discover_manifests_with_digests_in(dir: &Path) -> Vec<(ExternalPluginManifest, PathBuf, String)> {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = read_dir
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| {
            path.extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        })
        .collect();
    paths.sort();

    let mut out = Vec::new();
    for path in paths {
        let meta = match std::fs::metadata(&path) {
            Ok(m) if m.is_file() => m,
            _ => continue,
        };
        if meta.len() > MAX_MANIFEST_BYTES {
            eprintln!(
                "personas-desktop: skipping renderer plugin {}: manifest exceeds {} bytes",
                path.display(),
                MAX_MANIFEST_BYTES
            );
            continue;
        }
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(err) => {
                eprintln!(
                    "personas-desktop: skipping renderer plugin {}: {err}",
                    path.display()
                );
                continue;
            }
        };
        let manifest: ExternalPluginManifest = match serde_json::from_slice(&bytes) {
            Ok(m) => m,
            Err(err) => {
                eprintln!(
                    "personas-desktop: skipping renderer plugin {}: invalid JSON: {err}",
                    path.display()
                );
                continue;
            }
        };
        if let Err(err) = manifest.validate() {
            eprintln!(
                "personas-desktop: skipping renderer plugin {}: {err}",
                path.display()
            );
            continue;
        }
        let canonical_path =
            ai_personas::platform::canonicalize(&path).unwrap_or_else(|_| path.clone());
        let sha256 = hex::encode(Sha256::digest(&bytes));
        out.push((manifest, canonical_path, sha256));
    }
    out
}

pub struct ExternalPluginRenderer {
    manifest: ExternalPluginManifest,
    descriptor: RendererDescriptor,
    tool_available: OnceLock<bool>,
    user_promoted: bool,
}

impl ExternalPluginRenderer {
    pub fn new(manifest: ExternalPluginManifest) -> Self {
        Self::with_user_promoted(manifest, false)
    }

    pub fn with_user_promoted(manifest: ExternalPluginManifest, user_promoted: bool) -> Self {
        let description = if manifest.description.trim().is_empty() {
            format!(
                "External {} plugin ({})",
                manifest.output_kind.label(),
                manifest.label
            )
        } else {
            manifest.description.clone()
        };
        let tool_available = OnceLock::new();
        if manifest
            .requires_tool
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_none()
        {
            let _ = tool_available.set(true);
        }
        let effective_priority = if user_promoted {
            manifest.priority.clamp(1, 100)
        } else {
            manifest.priority.clamp(1, MAX_DEFAULT_PLUGIN_PRIORITY)
        };
        let descriptor = RendererDescriptor {
            id: manifest.id.clone(),
            label: manifest.label.clone(),
            group: manifest.output_kind.renderer_group(),
            base_priority: effective_priority,
            max_bytes: manifest.max_bytes.or(Some(DEFAULT_PLUGIN_MAX_INPUT_BYTES)),
            supports_inline: manifest.supports_inline,
            description,
        };
        Self {
            manifest,
            descriptor,
            tool_available,
            user_promoted,
        }
    }

    pub fn manifest(&self) -> &ExternalPluginManifest {
        &self.manifest
    }

    fn effective_priority(&self) -> i16 {
        if self.user_promoted {
            self.manifest.priority.clamp(1, 100)
        } else {
            self.manifest.priority.clamp(1, MAX_DEFAULT_PLUGIN_PRIORITY)
        }
    }

    fn is_tool_available(&self) -> bool {
        *self.tool_available.get_or_init(|| {
            match self
                .manifest
                .requires_tool
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(tool) => resolve_executable(tool).is_ok(),
                None => true,
            }
        })
    }

    fn matches_probe(&self, probe: &FileProbe) -> bool {
        if self
            .manifest
            .format_ids
            .iter()
            .any(|id| !id.is_empty() && id.eq_ignore_ascii_case(&probe.format_id))
        {
            return true;
        }
        if self.manifest.extensions.iter().any(|raw| {
            let clean = raw.trim().trim_start_matches('.');
            !clean.is_empty()
                && (clean.eq_ignore_ascii_case(&probe.ext)
                    || (!probe.compound_ext.is_empty()
                        && clean.eq_ignore_ascii_case(&probe.compound_ext)))
        }) {
            return true;
        }
        if !probe.declared_mime.is_empty()
            && self.manifest.mime_prefixes.iter().any(|prefix| {
                let p = prefix.trim();
                !p.is_empty() && starts_with_ascii_ignore_case(&probe.declared_mime, p)
            })
        {
            return true;
        }
        false
    }
}

impl FileRenderer for ExternalPluginRenderer {
    fn descriptor(&self) -> &RendererDescriptor {
        &self.descriptor
    }

    fn score(&self, probe: &FileProbe, profile: RenderProfile) -> Option<i16> {
        if self.tool_available.get() == Some(&false) {
            return None;
        }
        if matches!(profile, RenderProfile::InlineBounded { .. }) && !self.manifest.supports_inline
        {
            return None;
        }
        if let Some(limit) = self.descriptor.max_bytes {
            if probe.size > limit {
                return None;
            }
        }
        if let Some(limit) = profile.max_bytes() {
            if probe.size > limit {
                return None;
            }
        }
        if !self.matches_probe(probe) {
            return None;
        }
        self.is_tool_available()
            .then_some(self.effective_priority())
    }

    fn runs_external_process(&self) -> bool {
        true
    }

    fn render(&self, input: &RenderInput) -> Result<Box<dyn RenderedView>, String> {
        if PLUGIN_DELEGATE_DEPTH.with(|d| d.get()) > 0 {
            return Err("Nested external plugin invocation is suppressed.".into());
        }
        self.manifest.validate()?;
        if !self.is_tool_available() {
            let tool = self
                .manifest
                .requires_tool
                .as_deref()
                .map(str::trim)
                .unwrap_or("required tool");
            return Err(format!(
                "Plugin `{}` requires `{tool}`, which was not found on PATH.",
                self.manifest.label
            ));
        }

        let cap = self
            .descriptor
            .max_bytes
            .unwrap_or(DEFAULT_PLUGIN_MAX_INPUT_BYTES);
        let stage = tempfile::Builder::new()
            .prefix("personas-plugin-")
            .tempdir()
            .map_err(|e| format!("Could not create plugin sandbox directory: {e}"))?;

        let input_filename = sanitized_input_filename(&input.probe.ext);
        let input_path = stage.path().join(&input_filename);
        let output_path = stage.path().join(self.manifest.output_kind.output_filename());
        stage_plugin_input(input, &input_path, cap, &self.manifest.label)?;

        let executable = resolve_executable(&self.manifest.command[0])?;
        let input_str = input_path.to_string_lossy().into_owned();
        let output_str = output_path.to_string_lossy().into_owned();

        let mut used_output_placeholder = false;
        let args: Vec<String> = self.manifest.command[1..]
            .iter()
            .map(|arg| {
                if arg.contains("{output}") {
                    used_output_placeholder = true;
                }
                arg.replace("{input}", &input_str)
                    .replace("{output}", &output_str)
            })
            .collect();

        let timeout_secs = self.manifest.timeout_secs.clamp(1, 120);
        let stdout_bytes = run_sandboxed_plugin(
            &executable,
            &args,
            stage.path(),
            Duration::from_secs(timeout_secs),
            &self.manifest.label,
            !used_output_placeholder,
            &self.manifest.env_passthrough,
        )?;

        let output_bytes = match std::fs::symlink_metadata(&output_path) {
            Ok(meta) => {
                if ai_personas::platform::is_reparse_or_symlink(&meta) || !meta.is_file() {
                    return Err(format!(
                        "Plugin `{}` produced a symlink or non-regular output file; refusing to read.",
                        self.manifest.label
                    ));
                }
                read_file_capped(&output_path, MAX_PLUGIN_OUTPUT_BYTES)?
            }
            Err(_) if !used_output_placeholder && !stdout_bytes.is_empty() => stdout_bytes,
            Err(_) => {
                return Err(format!(
                    "Plugin `{}` completed without producing `{}`.",
                    self.manifest.label,
                    self.manifest.output_kind.output_filename()
                ));
            }
        };

        let output_len = output_bytes.len();
        let derived_name = format!(
            "{}.{}",
            self.manifest.id.replace(['/', '\\'], "_"),
            self.manifest.output_kind.output_filename()
        );
        let effective_mime = self
            .manifest
            .output_mime
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.manifest.output_kind.mime());
        let derived = RenderInput::from_bytes(derived_name, output_bytes, Some(effective_mime));

        // Delegate to the highest-priority built-in view (`code` / `structured` / `visual` / `html`)
        // registered in `RendererRegistry::standard()`, guarded against plugin re-entry.
        {
            let _guard = DelegateDepthGuard::enter();
            let reg = RendererRegistry::standard();
            let offers = reg.match_all(&derived.probe, RenderProfile::FullDesk);
            for offer in offers {
                if offer.id == "builtin.hex" || offer.id == self.descriptor.id {
                    continue;
                }
                if let Ok(inner) = reg.render_by_id(&offer.id, &derived) {
                    return Ok(Box::new(PluginDelegatingView::new(
                        self.descriptor.id.clone(),
                        self.descriptor.label.clone(),
                        self.manifest.output_kind,
                        output_len,
                        inner,
                    )));
                }
            }
            if self.manifest.output_kind == PluginOutputKind::Html {
                if let Ok(inner) = html_view::renderer().render(&derived) {
                    return Ok(Box::new(PluginDelegatingView::new(
                        self.descriptor.id.clone(),
                        self.descriptor.label.clone(),
                        self.manifest.output_kind,
                        output_len,
                        inner,
                    )));
                }
            }
        }

        // Self-contained native fallback view when no matching built-in renderer claimed the output.
        PluginFallbackView::from_output(
            self.descriptor.id.clone(),
            self.descriptor.label.clone(),
            self.manifest.output_kind,
            derived.bytes.as_deref().unwrap_or(&[]),
        )
        .map(|v| Box::new(v) as Box<dyn RenderedView>)
    }
}

fn starts_with_ascii_ignore_case(haystack: &str, prefix: &str) -> bool {
    haystack
        .as_bytes()
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix.as_bytes()))
}

fn contains_ascii_case_insensitive(haystack: &str, needle_lower: &str) -> bool {
    let n = needle_lower.as_bytes();
    if n.is_empty() {
        return true;
    }
    let h = haystack.as_bytes();
    if n.len() > h.len() {
        return false;
    }
    let first = n[0];
    if first.is_ascii_lowercase() {
        let first_upper = first.to_ascii_uppercase();
        for i in 0..=(h.len() - n.len()) {
            let b = h[i];
            if (b == first || b == first_upper) && h[i..i + n.len()].eq_ignore_ascii_case(n) {
                return true;
            }
        }
    } else {
        for i in 0..=(h.len() - n.len()) {
            if h[i] == first && h[i..i + n.len()].eq_ignore_ascii_case(n) {
                return true;
            }
        }
    }
    false
}

fn stage_plugin_input(
    input: &RenderInput,
    dst: &Path,
    cap: u64,
    label: &str,
) -> Result<(), String> {
    if let Some(buf) = &input.bytes {
        if (buf.len() as u64) > cap {
            return Err(format!("Input exceeds plugin `{label}` limit ({cap} bytes)."));
        }
        return std::fs::write(dst, &**buf)
            .map_err(|e| format!("Could not stage plugin input: {e}"));
    }
    let Some(path) = &input.path else {
        return Err("No file path or byte buffer available.".into());
    };
    let mut src = File::open(path).map_err(|e| format!("Could not open file: {e}"))?;
    if let Ok(meta) = src.metadata() {
        if meta.is_file() && meta.len() > cap {
            return Err(format!("Input exceeds plugin `{label}` limit ({cap} bytes)."));
        }
    }
    let mut dst_file =
        File::create(dst).map_err(|e| format!("Could not stage plugin input: {e}"))?;
    let mut limited = src.by_ref().take(cap.saturating_add(1));
    let copied = io::copy(&mut limited, &mut dst_file)
        .map_err(|e| format!("Could not stage plugin input: {e}"))?;
    if copied > cap {
        return Err(format!("Input exceeds plugin `{label}` limit ({cap} bytes)."));
    }
    Ok(())
}

fn sanitized_input_filename(ext: &str) -> String {
    let clean: String = ext
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(12)
        .collect();
    if clean.is_empty() {
        "input".to_owned()
    } else {
        format!("input.{clean}")
    }
}

struct PathLookupCache {
    raw_path: Option<std::ffi::OsString>,
    safe_path: std::ffi::OsString,
    safe_dirs: Vec<PathBuf>,
    resolved: HashMap<String, Option<PathBuf>>,
}

impl PathLookupCache {
    fn from_raw(raw_path: Option<std::ffi::OsString>) -> Self {
        let fallback = || {
            (
                vec![
                    PathBuf::from("/usr/local/bin"),
                    PathBuf::from("/usr/bin"),
                    PathBuf::from("/bin"),
                ],
                std::ffi::OsString::from("/usr/local/bin:/usr/bin:/bin"),
            )
        };
        let (safe_dirs, safe_path) = if let Some(raw) = raw_path.as_deref() {
            let dirs: Vec<PathBuf> = std::env::split_paths(raw)
                .filter(|dir| dir.is_absolute() && dir.is_dir())
                .collect();
            if !dirs.is_empty() {
                match std::env::join_paths(&dirs) {
                    Ok(joined) => (dirs, joined),
                    Err(_) => fallback(),
                }
            } else {
                fallback()
            }
        } else {
            fallback()
        };
        Self {
            raw_path,
            safe_path,
            safe_dirs,
            resolved: HashMap::new(),
        }
    }
}

fn path_lookup_cache() -> &'static RwLock<PathLookupCache> {
    static CACHE: OnceLock<RwLock<PathLookupCache>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(PathLookupCache::from_raw(std::env::var_os("PATH"))))
}

fn minimal_safe_path() -> std::ffi::OsString {
    let raw = std::env::var_os("PATH");
    let lock = path_lookup_cache();
    {
        let guard = lock.read().unwrap_or_else(|e| e.into_inner());
        if guard.raw_path == raw {
            return guard.safe_path.clone();
        }
    }
    let refreshed = PathLookupCache::from_raw(raw);
    let out = refreshed.safe_path.clone();
    let mut guard = lock.write().unwrap_or_else(|e| e.into_inner());
    *guard = refreshed;
    out
}

fn is_executable_file(path: &Path) -> bool {
    ai_personas::platform::is_executable_file(path)
}

fn resolve_executable(program: &str) -> Result<PathBuf, String> {
    let candidate = Path::new(program);
    if candidate.is_absolute() {
        if is_executable_file(candidate) {
            return Ok(ai_personas::platform::canonicalize(candidate)
                .unwrap_or_else(|_| candidate.to_path_buf()));
        }
        if let (Some(parent), Some(name)) = (candidate.parent(), candidate.file_name().and_then(|s| s.to_str())) {
            for full in ai_personas::platform::executable_candidates(parent, name) {
                if is_executable_file(&full) {
                    return Ok(ai_personas::platform::canonicalize(&full).unwrap_or(full));
                }
            }
        }
        return Err(format!(
            "Plugin executable `{program}` does not exist or is not executable."
        ));
    }
    if program.contains('/') || program.contains('\\') {
        return Err(format!(
            "Plugin executable `{program}` must be an absolute path or a bare command name on PATH."
        ));
    }
    let raw = std::env::var_os("PATH");
    let lock = path_lookup_cache();
    let dirs = {
        let guard = lock.read().unwrap_or_else(|e| e.into_inner());
        if guard.raw_path == raw {
            if let Some(cached) = guard.resolved.get(program) {
                return cached
                    .clone()
                    .ok_or_else(|| format!("Plugin executable `{program}` was not found on PATH."));
            }
            Some(guard.safe_dirs.clone())
        } else {
            None
        }
    };
    let dirs = match dirs {
        Some(dirs) => dirs,
        None => {
            let refreshed = PathLookupCache::from_raw(raw.clone());
            let dirs = refreshed.safe_dirs.clone();
            let mut guard = lock.write().unwrap_or_else(|e| e.into_inner());
            if guard.raw_path != raw {
                *guard = refreshed;
            }
            dirs
        }
    };
    let mut found: Option<PathBuf> = None;
    'outer: for dir in &dirs {
        for full in ai_personas::platform::executable_candidates(dir, program) {
            if is_executable_file(&full) {
                found = Some(ai_personas::platform::canonicalize(&full).unwrap_or(full));
                break 'outer;
            }
        }
    }
    {
        let mut guard = lock.write().unwrap_or_else(|e| e.into_inner());
        if guard.raw_path == raw && guard.resolved.len() < PATH_CACHE_MAX_ENTRIES {
            guard.resolved.insert(program.to_owned(), found.clone());
        }
    }
    found.ok_or_else(|| format!("Plugin executable `{program}` was not found on PATH."))
}

#[cfg(target_os = "linux")]
fn expected_audit_arch() -> Option<u32> {
    #[cfg(all(target_arch = "x86_64", target_endian = "little"))]
    return Some(0xC000_003E); // AUDIT_ARCH_X86_64
    #[cfg(all(target_arch = "aarch64", target_endian = "little"))]
    return Some(0xC000_00B7); // AUDIT_ARCH_AARCH64
    #[cfg(all(target_arch = "x86", target_endian = "little"))]
    return Some(0x4000_0003); // AUDIT_ARCH_I386
    #[cfg(all(target_arch = "arm", target_endian = "little"))]
    return Some(0x4000_0028); // AUDIT_ARCH_ARM
    #[cfg(all(target_arch = "riscv64", target_endian = "little"))]
    return Some(0xC000_00F3); // AUDIT_ARCH_RISCV64
    #[cfg(all(target_arch = "riscv32", target_endian = "little"))]
    return Some(0x4000_00F3); // AUDIT_ARCH_RISCV32
    #[cfg(all(target_arch = "powerpc64", target_endian = "little"))]
    return Some(0xC000_0015); // AUDIT_ARCH_PPC64LE
    #[cfg(all(target_arch = "powerpc64", target_endian = "big"))]
    return Some(0x8000_0015); // AUDIT_ARCH_PPC64
    #[cfg(all(target_arch = "s390x", target_endian = "big"))]
    return Some(0x8000_0016); // AUDIT_ARCH_S390X
    #[cfg(all(target_arch = "loongarch64", target_endian = "little"))]
    return Some(0xC000_0102); // AUDIT_ARCH_LOONGARCH64
    #[allow(unreachable_code)]
    None
}

#[cfg(target_os = "linux")]
fn deny_network(command: &mut Command) {
    const SECCOMP_DATA_NR_OFFSET: u32 = 0;
    const SECCOMP_DATA_ARCH_OFFSET: u32 = 4;
    #[cfg(target_endian = "little")]
    const SECCOMP_DATA_ARG0_LO_OFFSET: u32 = 16;
    #[cfg(target_endian = "big")]
    const SECCOMP_DATA_ARG0_LO_OFFSET: u32 = 20;

    let Some(expected_arch) = expected_audit_arch() else {
        unsafe {
            command.pre_exec(|| {
                Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "seccomp audit architecture unavailable for plugin sandbox",
                ))
            });
        }
        return;
    };

    let ins = |code: u16, jt, jf, k| libc::sock_filter { code, jt, jf, k };
    let ld = (libc::BPF_LD | libc::BPF_W | libc::BPF_ABS) as u16;
    let eq = (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16;
    let ret = (libc::BPF_RET | libc::BPF_K) as u16;
    let eperm = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;
    // Verify seccomp_data.arch to block foreign-ABI syscall number confusion,
    // deny SYS_socketpair and SYS_sendto outright, and allow SYS_socket only
    // for local AF_UNIX IPC while blocking AF_INET, AF_INET6, and all other
    // network socket domains with EPERM.
    let filter = [
        // [0] Load seccomp_data.arch
        ins(ld, 0, 0, SECCOMP_DATA_ARCH_OFFSET),
        // [1] If arch == expected_arch -> [3], else -> [2] (EPERM)
        ins(eq, 1, 0, expected_arch),
        // [2] Reject foreign-architecture syscalls
        ins(ret, 0, 0, eperm),
        // [3] Load syscall number from seccomp_data.nr
        ins(ld, 0, 0, SECCOMP_DATA_NR_OFFSET),
        // [4] If SYS_socketpair -> [9] (EPERM), else -> [5]
        ins(eq, 4, 0, libc::SYS_socketpair as u32),
        // [5] If SYS_sendto -> [9] (EPERM), else -> [6]
        ins(eq, 3, 0, libc::SYS_sendto as u32),
        // [6] If SYS_socket -> [7], else -> [10] (ALLOW)
        ins(eq, 0, 3, libc::SYS_socket as u32),
        // [7] Load args[0] (socket domain)
        ins(ld, 0, 0, SECCOMP_DATA_ARG0_LO_OFFSET),
        // [8] If AF_UNIX -> [10] (ALLOW), else -> [9] (EPERM)
        ins(eq, 1, 0, libc::AF_UNIX as u32),
        // [9] Reject non-AF_UNIX sockets, socketpair, and sendto with EPERM
        ins(ret, 0, 0, eperm),
        // [10] Allow syscall
        ins(ret, 0, 0, libc::SECCOMP_RET_ALLOW),
    ];
    // SAFETY: Only prctl and errno inspection run inside the forked child prior
    // to exec. `filter` is moved into the closure and remains alive until prctl copies it.
    unsafe {
        command.pre_exec(move || {
            let program = libc::sock_fprog {
                len: filter.len() as u16,
                filter: filter.as_ptr().cast_mut(),
            };
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || libc::prctl(
                    libc::PR_SET_SECCOMP,
                    libc::SECCOMP_MODE_FILTER,
                    &program,
                    0,
                    0,
                ) != 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

fn kill_child_group(child: &mut Child) {
    #[cfg(unix)]
    {
        if let Some(pid) = i32::try_from(child.id()).ok().filter(|&p| p > 1) {
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
        }
        let _ = child.kill();
    }
    #[cfg(not(unix))]
    {
        ai_personas::platform::kill_process_tree(child);
    }
    let _ = child.wait();
}

fn drain_capped(mut pipe: impl Read, max_bytes: usize) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = pipe.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if out.len() < max_bytes {
            let take = (max_bytes - out.len()).min(n);
            out.extend_from_slice(&buf[..take]);
        }
    }
    Ok(out)
}

fn drain_tail(mut pipe: impl Read, keep: usize) -> io::Result<Vec<u8>> {
    if keep == 0 {
        let mut sink = [0u8; 4096];
        while pipe.read(&mut sink)? != 0 {}
        return Ok(Vec::new());
    }
    let mut ring: Vec<u8> = Vec::new();
    let mut buf = [0u8; 4096];
    let mut pos = 0usize;
    let mut wrapped = false;
    loop {
        let n = pipe.read(&mut buf)?;
        if n == 0 {
            break;
        }
        let mut slice = &buf[..n];
        if !wrapped && ring.len() < keep {
            let take = (keep - ring.len()).min(slice.len());
            ring.extend_from_slice(&slice[..take]);
            slice = &slice[take..];
            if ring.len() == keep && !slice.is_empty() {
                wrapped = true;
                pos = 0;
            }
        }
        if !slice.is_empty() {
            wrapped = true;
            if slice.len() >= keep {
                ring.copy_from_slice(&slice[slice.len() - keep..]);
                pos = 0;
            } else {
                let first = (keep - pos).min(slice.len());
                ring[pos..pos + first].copy_from_slice(&slice[..first]);
                let rem = slice.len() - first;
                if rem > 0 {
                    ring[..rem].copy_from_slice(&slice[first..]);
                    pos = rem;
                } else {
                    pos = (pos + first) % keep;
                }
            }
        }
    }
    if !wrapped {
        return Ok(ring);
    }
    let mut kept = Vec::with_capacity(keep);
    kept.extend_from_slice(&ring[pos..]);
    kept.extend_from_slice(&ring[..pos]);
    Ok(kept)
}

fn read_file_capped(path: &Path, max_bytes: u64) -> Result<Vec<u8>, String> {
    let sym_meta = std::fs::symlink_metadata(path)
        .map_err(|e| format!("Could not stat plugin output: {e}"))?;
    if ai_personas::platform::is_reparse_or_symlink(&sym_meta) || !sym_meta.is_file() {
        return Err("Refusing to read symlink or non-regular plugin output file.".into());
    }
    let mut open_opts = std::fs::OpenOptions::new();
    open_opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open_opts.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = open_opts
        .open(path)
        .map_err(|e| format!("Could not open plugin output: {e}"))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("Could not stat opened plugin output: {e}"))?;
    if !meta.is_file() {
        return Err("Refusing to read non-regular plugin output file.".into());
    }
    if meta.len() > max_bytes {
        return Err(format!(
            "Plugin output exceeded maximum allowed size ({max_bytes} bytes)."
        ));
    }
    let hint = (meta.len() as usize).min(16 * 1024 * 1024);
    let mut out = Vec::with_capacity(hint);
    file.by_ref()
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut out)
        .map_err(|e| format!("Could not read plugin output: {e}"))?;
    if (out.len() as u64) > max_bytes {
        return Err(format!(
            "Plugin output exceeded maximum allowed size ({max_bytes} bytes)."
        ));
    }
    Ok(out)
}

fn run_sandboxed_plugin(
    executable: &Path,
    args: &[String],
    sandbox_dir: &Path,
    timeout: Duration,
    label: &str,
    capture_full_stdout: bool,
    env_passthrough: &[String],
) -> Result<Vec<u8>, String> {
    if is_active_plugin_cancelled() {
        return Err(format!("Plugin `{label}` cancelled."));
    }
    let mut command = Command::new(executable);
    command.args(args).current_dir(sandbox_dir);
    ai_personas::platform::apply_clean_env(&mut command, sandbox_dir, false);
    command
        .env("PATH", minimal_safe_path())
        .env("XDG_CACHE_HOME", sandbox_dir)
        .env("LANG", "C.UTF-8")
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    for raw_name in env_passthrough {
        let name = raw_name.trim();
        if !is_allowed_env_passthrough(name) {
            continue;
        }
        if let Some(val) = std::env::var_os(name) {
            if !val.is_empty() && !val.to_string_lossy().contains('\0') {
                command.env(name, val);
            }
        }
    }

    ai_personas::platform::configure_no_window(&mut command);
    ai_personas::platform::configure_process_group(&mut command);

    #[cfg(target_os = "linux")]
    deny_network(&mut command);

    let mut child = command
        .spawn()
        .map_err(|e| format!("Could not start plugin `{label}`: {e}"))?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| format!("Plugin `{label}` stdout pipe unavailable."))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| format!("Plugin `{label}` stderr pipe unavailable."))?;

    let deadline = Instant::now() + timeout;
    let stdout_cap = if capture_full_stdout {
        (MAX_PLUGIN_OUTPUT_BYTES as usize).saturating_add(1)
    } else {
        MAX_PLUGIN_DIAGNOSTIC_BYTES
    };

    std::thread::scope(|threads| {
        let out_handle = threads.spawn(move || drain_capped(stdout, stdout_cap));
        let err_handle = threads.spawn(move || drain_tail(stderr, MAX_PLUGIN_DIAGNOSTIC_BYTES));

        let mut poll_ms = 2u64;
        let status = loop {
            if is_active_plugin_cancelled() {
                kill_child_group(&mut child);
                break Err(format!("Plugin `{label}` cancelled."));
            }
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => {
                    let now = Instant::now();
                    if now >= deadline {
                        kill_child_group(&mut child);
                        break Err(format!(
                            "Plugin `{label}` timed out after {}s.",
                            timeout.as_secs()
                        ));
                    }
                    let wait = Duration::from_millis(poll_ms)
                        .min(deadline.saturating_duration_since(now));
                    std::thread::sleep(wait);
                    poll_ms = (poll_ms * 2).min(30);
                }
                Err(err) => {
                    kill_child_group(&mut child);
                    break Err(format!("Could not monitor plugin `{label}`: {err}"));
                }
            }
        }?;

        let out_bytes = out_handle
            .join()
            .map_err(|_| format!("Could not read stdout from plugin `{label}`."))?
            .map_err(|e| format!("Could not read stdout from plugin `{label}`: {e}"))?;
        let err_bytes = err_handle
            .join()
            .map_err(|_| format!("Could not read stderr from plugin `{label}`."))?
            .map_err(|e| format!("Could not read stderr from plugin `{label}`: {e}"))?;

        if !status.success() {
            let diag = String::from_utf8_lossy(&err_bytes).trim().to_owned();
            return Err(if diag.is_empty() {
                format!("Plugin `{label}` exited with {status}.")
            } else {
                format!("Plugin `{label}` exited with {status}: {diag}")
            });
        }
        if capture_full_stdout && (out_bytes.len() as u64) > MAX_PLUGIN_OUTPUT_BYTES {
            return Err(format!(
                "Plugin `{label}` stdout exceeded maximum allowed size ({MAX_PLUGIN_OUTPUT_BYTES} bytes)."
            ));
        }
        Ok(out_bytes)
    })
}

struct PluginDelegatingView {
    renderer_id: String,
    label: String,
    prefix_chips: Vec<MetadataChip>,
    inner: Box<dyn RenderedView>,
}

impl PluginDelegatingView {
    fn new(
        renderer_id: String,
        label: String,
        output_kind: PluginOutputKind,
        output_bytes_len: usize,
        inner: Box<dyn RenderedView>,
    ) -> Self {
        let mut prefix_chips = Vec::with_capacity(if output_bytes_len > 0 { 2 } else { 1 });
        prefix_chips.push(MetadataChip::tinted(
            format!("Plugin · {}", output_kind.label()),
            Color32::from_rgb(126, 178, 224),
        ));
        if output_bytes_len > 0 {
            prefix_chips.push(MetadataChip::plain(format!(
                "Output {}",
                format_compact_bytes(output_bytes_len as u64)
            )));
        }
        Self {
            renderer_id,
            label,
            prefix_chips,
            inner,
        }
    }
}

impl RenderedView for PluginDelegatingView {
    fn renderer_id(&self) -> &str {
        &self.renderer_id
    }

    fn label(&self) -> &str {
        &self.label
    }

    fn capabilities(&self) -> ViewCapabilities {
        self.inner.capabilities()
    }

    fn on_command(&mut self, cmd: ViewCommand, ctx: &egui::Context) {
        self.inner.on_command(cmd, ctx);
    }

    fn find_next(&mut self) {
        self.inner.find_next();
    }

    fn find_prev(&mut self) {
        self.inner.find_prev();
    }

    fn find_status(&self) -> Option<(usize, usize)> {
        self.inner.find_status()
    }

    fn set_hosted_chrome(&mut self, hosted: bool) {
        self.inner.set_hosted_chrome(hosted);
    }

    fn metadata_chips(&self) -> Vec<MetadataChip> {
        let inner_chips = self.inner.metadata_chips();
        let mut chips = Vec::with_capacity(self.prefix_chips.len() + inner_chips.len());
        chips.extend(self.prefix_chips.iter().cloned());
        chips.extend(inner_chips);
        chips
    }

    fn ui(&mut self, ui: &mut egui::Ui, actions: &mut Vec<ShellAction>) {
        self.inner.ui(ui, actions);
    }
}

fn compute_line_ranges(text: &str) -> Vec<(usize, usize)> {
    let base = text.as_ptr() as usize;
    text.lines()
        .map(|line| {
            let start = line.as_ptr() as usize - base;
            (start, start + line.len())
        })
        .collect()
}

fn recompute_text_matches(
    text: &str,
    line_ranges: &[(usize, usize)],
    find: &str,
    matched_lines: &mut Vec<bool>,
) {
    let trimmed = find.trim();
    if trimmed.is_empty() {
        matched_lines.clear();
        return;
    }
    let needle_lower = trimmed.to_ascii_lowercase();
    matched_lines.clear();
    matched_lines.reserve(line_ranges.len());
    for &(start, end) in line_ranges {
        matched_lines.push(contains_ascii_case_insensitive(
            &text[start..end],
            &needle_lower,
        ));
    }
}

enum FallbackPayload {
    Text {
        text: String,
        line_ranges: Vec<(usize, usize)>,
        find: String,
        matched_lines: Vec<bool>,
        wrap: bool,
    },
    Markdown {
        text: String,
    },
    Json {
        value: serde_json::Value,
        pretty: String,
    },
    Image {
        tex_name: String,
        pending: Option<egui::ColorImage>,
        texture: Option<egui::TextureHandle>,
        dims_label: String,
        zoom: f32,
        fit: bool,
    },
}

struct PluginFallbackView {
    renderer_id: String,
    label: String,
    chips: Vec<MetadataChip>,
    payload: FallbackPayload,
}

impl PluginFallbackView {
    fn from_output(
        renderer_id: String,
        label: String,
        output_kind: PluginOutputKind,
        bytes: &[u8],
    ) -> Result<Self, String> {
        let mut chips = Vec::with_capacity(2);
        chips.push(MetadataChip::tinted(
            format!("Plugin · {}", output_kind.label()),
            Color32::from_rgb(126, 178, 224),
        ));
        let payload = match output_kind {
            PluginOutputKind::Text | PluginOutputKind::Html => {
                let text = decode_text_bytes(bytes)
                    .unwrap_or_else(|| String::from_utf8_lossy(bytes).into_owned());
                let line_ranges = compute_line_ranges(&text);
                chips.push(MetadataChip::plain(format!("{} lines", line_ranges.len())));
                FallbackPayload::Text {
                    text,
                    line_ranges,
                    find: String::new(),
                    matched_lines: Vec::new(),
                    wrap: false,
                }
            }
            PluginOutputKind::Markdown => {
                let text = decode_text_bytes(bytes)
                    .unwrap_or_else(|| String::from_utf8_lossy(bytes).into_owned());
                chips.push(MetadataChip::plain(format!("{} lines", text.lines().count())));
                FallbackPayload::Markdown { text }
            }
            PluginOutputKind::Json => {
                let value: serde_json::Value = serde_json::from_slice(bytes)
                    .map_err(|e| format!("Plugin returned invalid JSON: {e}"))?;
                let pretty = serde_json::to_string_pretty(&value)
                    .unwrap_or_else(|_| String::from_utf8_lossy(bytes).into_owned());
                chips.push(MetadataChip::plain("JSON tree"));
                FallbackPayload::Json { value, pretty }
            }
            PluginOutputKind::Svg => {
                let preview = ai_personas::vector_preview::render(bytes, 2.0, None)
                    .map_err(|e| format!("Plugin returned invalid SVG: {e}"))?;
                let pixmap = preview.pixels;
                let dims = (pixmap.width() as usize, pixmap.height() as usize);
                let image = egui::ColorImage::from_rgba_premultiplied(
                    [dims.0, dims.1],
                    pixmap.data(),
                );
                let dims_label = format!("{} × {} px", dims.0, dims.1);
                chips.push(MetadataChip::plain(dims_label.clone()));
                let tex_id = NEXT_PLUGIN_TEX_ID.fetch_add(1, Ordering::Relaxed);
                FallbackPayload::Image {
                    tex_name: format!("plugin-img-{tex_id}"),
                    pending: Some(image),
                    texture: None,
                    dims_label,
                    zoom: 1.0,
                    fit: true,
                }
            }
            PluginOutputKind::Png => {
                let mut dim_reader =
                    image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png);
                dim_reader.limits(plugin_image_limits());
                let (w, h) = dim_reader
                    .into_dimensions()
                    .map_err(|e| format!("Plugin returned invalid PNG: {e}"))?;
                if w > MAX_RASTER_DIM
                    || h > MAX_RASTER_DIM
                    || u64::from(w).saturating_mul(u64::from(h)) > MAX_RASTER_PIXELS
                {
                    return Err(format!(
                        "Plugin PNG dimensions {w} × {h} exceed preview budget."
                    ));
                }
                let mut dec_reader =
                    image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png);
                dec_reader.limits(plugin_image_limits());
                let decoded = dec_reader
                    .decode()
                    .map_err(|e| format!("Plugin returned invalid PNG: {e}"))?;
                let rgba = decoded.into_rgba8();
                let dims = (rgba.width() as usize, rgba.height() as usize);
                let image =
                    egui::ColorImage::from_rgba_unmultiplied([dims.0, dims.1], rgba.as_raw());
                let dims_label = format!("{} × {} px", dims.0, dims.1);
                chips.push(MetadataChip::plain(dims_label.clone()));
                let tex_id = NEXT_PLUGIN_TEX_ID.fetch_add(1, Ordering::Relaxed);
                FallbackPayload::Image {
                    tex_name: format!("plugin-img-{tex_id}"),
                    pending: Some(image),
                    texture: None,
                    dims_label,
                    zoom: 1.0,
                    fit: true,
                }
            }
        };
        Ok(Self {
            renderer_id,
            label,
            chips,
            payload,
        })
    }
}

impl RenderedView for PluginFallbackView {
    fn renderer_id(&self) -> &str {
        &self.renderer_id
    }

    fn label(&self) -> &str {
        &self.label
    }

    fn capabilities(&self) -> ViewCapabilities {
        match &self.payload {
            FallbackPayload::Text { .. } => ViewCapabilities {
                searchable: true,
                copyable: true,
                zoomable: false,
                wrappable: true,
            },
            FallbackPayload::Markdown { .. } | FallbackPayload::Json { .. } => ViewCapabilities {
                searchable: false,
                copyable: true,
                zoomable: false,
                wrappable: false,
            },
            FallbackPayload::Image { .. } => ViewCapabilities {
                searchable: false,
                copyable: false,
                zoomable: true,
                wrappable: false,
            },
        }
    }

    fn on_command(&mut self, cmd: ViewCommand, ctx: &egui::Context) {
        match (&mut self.payload, cmd) {
            (
                FallbackPayload::Text {
                    text,
                    line_ranges,
                    find,
                    matched_lines,
                    ..
                },
                ViewCommand::Find(q),
            ) => {
                if *find != q {
                    *find = q;
                    recompute_text_matches(text, line_ranges, find, matched_lines);
                }
            }
            (FallbackPayload::Text { wrap, .. }, ViewCommand::ToggleWrap) => *wrap = !*wrap,
            (FallbackPayload::Text { text, .. }, ViewCommand::Copy)
            | (FallbackPayload::Markdown { text }, ViewCommand::Copy) => {
                ctx.copy_text(text.clone());
            }
            (FallbackPayload::Json { pretty, .. }, ViewCommand::Copy) => {
                ctx.copy_text(pretty.clone());
            }
            (FallbackPayload::Image { zoom, fit, .. }, ViewCommand::ResetZoom) => {
                *zoom = 1.0;
                *fit = true;
            }
            _ => {}
        }
    }

    fn metadata_chips(&self) -> Vec<MetadataChip> {
        self.chips.clone()
    }

    fn ui(&mut self, ui: &mut egui::Ui, _actions: &mut Vec<ShellAction>) {
        let p = theme::palette(ui);
        match &mut self.payload {
            FallbackPayload::Text {
                text,
                line_ranges,
                find,
                matched_lines,
                wrap,
            } => {
                let has_find = !find.trim().is_empty();
                if !has_find && !*wrap {
                    egui::ScrollArea::both()
                        .id_salt(("plugin-text", &self.renderer_id))
                        .show(ui, |ui| {
                            document::code(ui, text, "");
                        });
                } else if !*wrap {
                    let row_height = ui.text_style_height(&egui::TextStyle::Monospace);
                    let hl_ink = p.ink_on(p.accent, p.selection);
                    egui::ScrollArea::both()
                        .id_salt(("plugin-text", &self.renderer_id))
                        .show_rows(ui, row_height, line_ranges.len(), |ui, row_range| {
                            for row in row_range {
                                let (start, end) = line_ranges[row];
                                let line = &text[start..end];
                                let matched = matched_lines.get(row).copied().unwrap_or(false);
                                let rich = if matched {
                                    RichText::new(line)
                                        .monospace()
                                        .background_color(p.selection)
                                        .color(hl_ink)
                                } else {
                                    RichText::new(line).monospace().color(p.text)
                                };
                                ui.add(
                                    egui::Label::new(rich).wrap_mode(egui::TextWrapMode::Extend),
                                );
                            }
                        });
                } else if !has_find {
                    egui::ScrollArea::vertical()
                        .id_salt(("plugin-text", &self.renderer_id))
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(text.as_str()).monospace().color(p.text),
                                )
                                .wrap(),
                            );
                        });
                } else {
                    let hl_ink = p.ink_on(p.accent, p.selection);
                    egui::ScrollArea::vertical()
                        .id_salt(("plugin-text", &self.renderer_id))
                        .show(ui, |ui| {
                            for (row, &(start, end)) in line_ranges.iter().enumerate() {
                                let line = &text[start..end];
                                let matched = matched_lines.get(row).copied().unwrap_or(false);
                                let rich = if matched {
                                    RichText::new(line)
                                        .monospace()
                                        .background_color(p.selection)
                                        .color(hl_ink)
                                } else {
                                    RichText::new(line).monospace().color(p.text)
                                };
                                ui.add(egui::Label::new(rich).wrap());
                            }
                        });
                }
            }
            FallbackPayload::Markdown { text } => {
                egui::ScrollArea::vertical()
                    .id_salt(("plugin-md", &self.renderer_id))
                    .show(ui, |ui| {
                        document::markdown(ui, text);
                    });
            }
            FallbackPayload::Json { value, .. } => {
                egui::ScrollArea::vertical()
                    .id_salt(("plugin-json", &self.renderer_id))
                    .show(ui, |ui| {
                        data_view::parameters(ui, value);
                    });
            }
            FallbackPayload::Image {
                tex_name,
                pending,
                texture,
                dims_label,
                zoom,
                fit,
            } => {
                if texture.is_none() {
                    if let Some(img) = pending.take() {
                        *texture = Some(ui.ctx().load_texture(
                            tex_name.clone(),
                            img,
                            egui::TextureOptions::LINEAR,
                        ));
                    }
                }
                let Some(tex) = texture.as_ref() else {
                    return;
                };
                ui.horizontal(|ui| {
                    if ui.small_button("Fit").clicked() {
                        *fit = true;
                    }
                    if ui.small_button("100%").clicked() {
                        *fit = false;
                        *zoom = 1.0;
                    }
                    if ui.small_button("−").clicked() {
                        *fit = false;
                        *zoom = (*zoom / 1.25).clamp(0.1, 8.0);
                    }
                    if ui.small_button("+").clicked() {
                        *fit = false;
                        *zoom = (*zoom * 1.25).clamp(0.1, 8.0);
                    }
                    ui.weak(dims_label.as_str());
                });
                ui.add_space(4.0);
                egui::ScrollArea::both()
                    .id_salt(("plugin-img-scroll", &self.renderer_id))
                    .show(ui, |ui| {
                        let avail = ui.available_size();
                        let tex_size = tex.size_vec2().max(egui::vec2(1.0, 1.0));
                        let scale = if *fit {
                            (avail.x / tex_size.x).min(avail.y / tex_size.y).min(1.0).max(0.05)
                        } else {
                            *zoom
                        };
                        let draw_size = tex_size * scale;
                        let (rect, _) = ui.allocate_exact_size(draw_size, egui::Sense::hover());
                        ui.painter().image(
                            tex.id(),
                            rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    });
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
enum VideoCacheKey {
    File {
        path: PathBuf,
        len: u64,
        modified: SystemTime,
    },
    Memory {
        len: usize,
        sha256: [u8; 32],
    },
}

#[derive(Clone)]
struct CachedContactSheet {
    image: Arc<egui::ColorImage>,
    source_dims: (u32, u32),
    meta: VideoProbeMeta,
}

/// Automatic built-in host adapter that renders a 2×2 video contact-sheet PNG
/// via `ffmpeg` into the studio `ImageCanvas` when `ffmpeg` is available on `PATH`.
pub struct FfmpegVideoContactSheetRenderer {
    ffmpeg_path: OnceLock<Option<PathBuf>>,
    descriptor: RendererDescriptor,
    cache: Mutex<VecDeque<(VideoCacheKey, CachedContactSheet)>>,
}

impl FfmpegVideoContactSheetRenderer {
    fn make_descriptor() -> RendererDescriptor {
        RendererDescriptor::builtin(
            "builtin.ffmpeg_contact_sheet",
            "Contact Sheet",
            RendererGroup::Visual,
            84,
            Some(MAX_VIDEO_INPUT_BYTES),
            false,
            "2×2 video contact-sheet preview generated locally via ffmpeg",
        )
    }

    pub fn new(ffmpeg_path: PathBuf) -> Self {
        let resolved = OnceLock::new();
        let _ = resolved.set(Some(ffmpeg_path));
        Self {
            ffmpeg_path: resolved,
            descriptor: Self::make_descriptor(),
            cache: Mutex::new(VecDeque::with_capacity(FFMPEG_SHEET_CACHE_CAP)),
        }
    }

    pub fn lazy() -> Self {
        Self {
            ffmpeg_path: OnceLock::new(),
            descriptor: Self::make_descriptor(),
            cache: Mutex::new(VecDeque::with_capacity(FFMPEG_SHEET_CACHE_CAP)),
        }
    }

    fn resolved_ffmpeg(&self) -> Option<&Path> {
        self.ffmpeg_path
            .get_or_init(|| resolve_executable("ffmpeg").ok())
            .as_deref()
    }

    fn lookup_cache(&self, key: &VideoCacheKey) -> Option<CachedContactSheet> {
        let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let idx = guard.iter().position(|(k, _)| k == key)?;
        let entry = guard.remove(idx)?;
        let result = entry.1.clone();
        guard.push_back(entry);
        Some(result)
    }

    fn store_cache(&self, key: VideoCacheKey, value: CachedContactSheet) {
        let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(idx) = guard.iter().position(|(k, _)| k == &key) {
            guard.remove(idx);
        } else if guard.len() >= FFMPEG_SHEET_CACHE_CAP {
            guard.pop_front();
        }
        guard.push_back((key, value));
    }
}

impl FileRenderer for FfmpegVideoContactSheetRenderer {
    fn descriptor(&self) -> &RendererDescriptor {
        &self.descriptor
    }

    fn score(&self, probe: &FileProbe, profile: RenderProfile) -> Option<i16> {
        if self.ffmpeg_path.get().is_some_and(Option::is_none) {
            return None;
        }
        if matches!(profile, RenderProfile::InlineBounded { .. }) {
            return None;
        }
        if probe.size > MAX_VIDEO_INPUT_BYTES {
            return None;
        }
        if matches!(
            probe.format_id.as_str(),
            "mp4" | "webm" | "mkv" | "mov" | "avi" | "m4v"
        ) || matches!(
            probe.ext.as_str(),
            "mp4" | "webm" | "mkv" | "mov" | "avi" | "m4v"
        ) {
            return self.resolved_ffmpeg().is_some().then_some(84);
        }
        None
    }

    fn runs_external_process(&self) -> bool {
        true
    }

    fn render(&self, input: &RenderInput) -> Result<Box<dyn RenderedView>, String> {
        let Some(ffmpeg_path) = self.resolved_ffmpeg() else {
            return Err("ffmpeg was not found on PATH.".into());
        };

        let (canonical_path, cache_key) = if let Some(path) = &input.path {
            let canonical =
                ai_personas::platform::canonicalize(path).unwrap_or_else(|_| path.clone());
            let key = std::fs::metadata(&canonical).ok().and_then(|m| {
                Some(VideoCacheKey::File {
                    path: canonical.clone(),
                    len: m.len(),
                    modified: m.modified().ok()?,
                })
            });
            (Some(canonical), key)
        } else if let Some(buf) = &input.bytes {
            if (buf.len() as u64) > MAX_VIDEO_STAGED_BYTES {
                return Err(format!(
                    "In-memory video exceeds ffmpeg staging limit ({} bytes).",
                    MAX_VIDEO_STAGED_BYTES
                ));
            }
            let key = (buf.len() <= FFMPEG_MEM_HASH_CAP).then(|| VideoCacheKey::Memory {
                len: buf.len(),
                sha256: Sha256::digest(buf).into(),
            });
            (None, key)
        } else {
            return Err("No file path or byte buffer available.".into());
        };

        if let Some(ref key) = cache_key {
            if let Some(cached) = self.lookup_cache(key) {
                return Ok(Box::new(build_contact_sheet_view(
                    cached.image,
                    cached.source_dims,
                    &cached.meta,
                    input.probe.presentation.tag,
                    &input.display_name,
                )));
            }
        }

        let stage = tempfile::Builder::new()
            .prefix("personas-ffmpeg-")
            .tempdir()
            .map_err(|e| format!("Could not create ffmpeg sandbox directory: {e}"))?;

        let source_path = if let Some(canonical) = canonical_path {
            canonical
        } else if let Some(buf) = &input.bytes {
            let staged = stage.path().join(sanitized_input_filename(&input.probe.ext));
            std::fs::write(&staged, &**buf)
                .map_err(|e| format!("Could not stage video input for ffmpeg: {e}"))?;
            staged
        } else {
            return Err("No file path or byte buffer available.".into());
        };

        let meta = probe_video_metadata(&source_path, stage.path());
        let output_path = stage.path().join("contact_sheet.png");
        let input_str = source_path.to_string_lossy().into_owned();
        let output_str = output_path.to_string_lossy().into_owned();
        let empty_env: [String; 0] = [];

        let mut produced = false;
        if let Some(duration) = meta.duration_secs.filter(|d| d.is_finite() && *d >= 1.5) {
            let t0 = duration * 0.12;
            let t1 = duration * 0.37;
            let t2 = duration * 0.62;
            let t3 = duration * 0.87;
            let filter_graph = concat!(
                "[0:v]scale=480:270:force_original_aspect_ratio=decrease,",
                "pad=486:276:(ow-iw)/2:(oh-ih)/2:color=#1b1d1f[v0];",
                "[1:v]scale=480:270:force_original_aspect_ratio=decrease,",
                "pad=486:276:(ow-iw)/2:(oh-ih)/2:color=#1b1d1f[v1];",
                "[2:v]scale=480:270:force_original_aspect_ratio=decrease,",
                "pad=486:276:(ow-iw)/2:(oh-ih)/2:color=#1b1d1f[v2];",
                "[3:v]scale=480:270:force_original_aspect_ratio=decrease,",
                "pad=486:276:(ow-iw)/2:(oh-ih)/2:color=#1b1d1f[v3];",
                "[v0][v1]hstack=inputs=2[top];",
                "[v2][v3]hstack=inputs=2[bot];",
                "[top][bot]vstack=inputs=2[out]"
            );
            let args: Vec<String> = vec![
                "-hide_banner".into(),
                "-loglevel".into(),
                "error".into(),
                "-nostdin".into(),
                "-y".into(),
                "-protocol_whitelist".into(),
                "file".into(),
                "-ss".into(),
                format!("{t0:.3}"),
                "-i".into(),
                input_str.clone(),
                "-ss".into(),
                format!("{t1:.3}"),
                "-i".into(),
                input_str.clone(),
                "-ss".into(),
                format!("{t2:.3}"),
                "-i".into(),
                input_str.clone(),
                "-ss".into(),
                format!("{t3:.3}"),
                "-i".into(),
                input_str.clone(),
                "-filter_complex".into(),
                filter_graph.into(),
                "-map".into(),
                "[out]".into(),
                "-frames:v".into(),
                "1".into(),
                "-f".into(),
                "image2".into(),
                output_str.clone(),
            ];
            if run_sandboxed_plugin(
                ffmpeg_path,
                &args,
                stage.path(),
                Duration::from_secs(25),
                "ffmpeg contact sheet",
                false,
                &empty_env,
            )
            .is_ok()
                && std::fs::symlink_metadata(&output_path).is_ok_and(|m| {
                    m.is_file() && !ai_personas::platform::is_reparse_or_symlink(&m)
                })
            {
                produced = true;
            }
        }

        if !produced {
            let fallback_args: Vec<String> = vec![
                "-hide_banner".into(),
                "-loglevel".into(),
                "error".into(),
                "-nostdin".into(),
                "-y".into(),
                "-protocol_whitelist".into(),
                "file".into(),
                "-i".into(),
                input_str,
                "-vf".into(),
                "scale=480:270:force_original_aspect_ratio=decrease,pad=480:270:(ow-iw)/2:(oh-ih)/2:color=#1b1d1f,tile=2x2:padding=6:margin=6:color=#1b1d1f".into(),
                "-frames:v".into(),
                "1".into(),
                "-f".into(),
                "image2".into(),
                output_str,
            ];
            run_sandboxed_plugin(
                ffmpeg_path,
                &fallback_args,
                stage.path(),
                Duration::from_secs(25),
                "ffmpeg contact sheet",
                false,
                &empty_env,
            )?;
        }

        let png_bytes = read_file_capped(&output_path, MAX_PLUGIN_OUTPUT_BYTES)?;
        let mut dim_reader =
            image::ImageReader::with_format(Cursor::new(&png_bytes), image::ImageFormat::Png);
        dim_reader.limits(plugin_image_limits());
        let (pw, ph) = dim_reader
            .into_dimensions()
            .map_err(|e| format!("ffmpeg produced invalid PNG contact sheet: {e}"))?;
        if pw > MAX_RASTER_DIM
            || ph > MAX_RASTER_DIM
            || u64::from(pw).saturating_mul(u64::from(ph)) > MAX_RASTER_PIXELS
        {
            return Err(format!(
                "Contact-sheet dimensions {pw} × {ph} px exceed preview budget."
            ));
        }
        let mut dec_reader =
            image::ImageReader::with_format(Cursor::new(&png_bytes), image::ImageFormat::Png);
        dec_reader.limits(plugin_image_limits());
        let decoded = dec_reader
            .decode()
            .map_err(|e| format!("ffmpeg produced invalid PNG contact sheet: {e}"))?;
        let w = decoded.width().max(1);
        let h = decoded.height().max(1);
        let rgba = decoded.into_rgba8();
        let color_image = Arc::new(egui::ColorImage::from_rgba_unmultiplied(
            [rgba.width() as usize, rgba.height() as usize],
            rgba.as_raw(),
        ));

        if let Some(key) = cache_key {
            self.store_cache(
                key,
                CachedContactSheet {
                    image: Arc::clone(&color_image),
                    source_dims: (w, h),
                    meta: meta.clone(),
                },
            );
        }

        Ok(Box::new(build_contact_sheet_view(
            color_image,
            (w, h),
            &meta,
            input.probe.presentation.tag,
            &input.display_name,
        )))
    }
}

fn build_contact_sheet_view(
    color_image: Arc<egui::ColorImage>,
    source_dims: (u32, u32),
    meta: &VideoProbeMeta,
    format_tag: &'static str,
    display_name: &str,
) -> FfmpegContactSheetView {
    let (w, h) = source_dims;
    let mut chips = Vec::with_capacity(6);
    chips.push(MetadataChip::tinted("2×2 Sheet", theme::BLUE));
    chips.push(MetadataChip::plain(format_tag));
    if let Some((vw, vh)) = meta.dimensions {
        chips.push(MetadataChip::plain(format!("{vw} × {vh}")));
    }
    if let Some(dur) = meta.duration_secs {
        chips.push(MetadataChip::plain(format_video_duration(dur)));
    }
    if let Some(codec) = &meta.codec {
        chips.push(MetadataChip::plain(codec.to_ascii_uppercase()));
    }
    chips.push(MetadataChip::plain(format!("Sheet {w} × {h} px")));

    let mut summary = format!("{display_name} · Video 2×2 contact sheet");
    if let Some((vw, vh)) = meta.dimensions {
        let _ = write!(summary, " · {vw}×{vh}");
    }
    if let Some(dur) = meta.duration_secs {
        let _ = write!(summary, " · {}", format_video_duration(dur));
    }
    if let Some(codec) = &meta.codec {
        let _ = write!(summary, " · {}", codec.to_ascii_uppercase());
    }

    let tex_id = NEXT_VIDEO_TEX_ID.fetch_add(1, Ordering::Relaxed);
    FfmpegContactSheetView {
        tex_name: format!("ffmpeg-contact-sheet-{tex_id}"),
        pending: Some(color_image),
        texture: None,
        canvas: ImageCanvasState::with_backdrop(ImageBackdrop::Dark),
        source_dims,
        chips,
        copy_payload: summary,
    }
}

#[derive(Clone, Default)]
struct VideoProbeMeta {
    duration_secs: Option<f64>,
    dimensions: Option<(u32, u32)>,
    codec: Option<String>,
}

fn probe_video_metadata(source: &Path, sandbox_dir: &Path) -> VideoProbeMeta {
    let Ok(ffprobe) = resolve_executable("ffprobe") else {
        return VideoProbeMeta::default();
    };
    let args: Vec<String> = vec![
        "-v".into(),
        "error".into(),
        "-select_streams".into(),
        "v:0".into(),
        "-show_entries".into(),
        "stream=codec_name,width,height:format=duration".into(),
        "-of".into(),
        "default=noprint_wrappers=1".into(),
        source.to_string_lossy().into_owned(),
    ];
    let empty_env: [String; 0] = [];
    let Ok(stdout) = run_sandboxed_plugin(
        &ffprobe,
        &args,
        sandbox_dir,
        Duration::from_secs(5),
        "ffprobe",
        true,
        &empty_env,
    ) else {
        return VideoProbeMeta::default();
    };
    let text = String::from_utf8_lossy(&stdout);
    let mut meta = VideoProbeMeta::default();
    let mut width: Option<u32> = None;
    let mut height: Option<u32> = None;
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let val = v.trim();
        match k.trim() {
            "duration" => {
                if let Ok(d) = val.parse::<f64>() {
                    if d.is_finite() && d > 0.0 {
                        meta.duration_secs = Some(d);
                    }
                }
            }
            "width" => {
                width = val.parse::<u32>().ok().filter(|&n| n > 0);
            }
            "height" => {
                height = val.parse::<u32>().ok().filter(|&n| n > 0);
            }
            "codec_name" if !val.is_empty() => {
                meta.codec = Some(val.to_owned());
            }
            _ => {}
        }
    }
    if let (Some(w), Some(h)) = (width, height) {
        meta.dimensions = Some((w, h));
    }
    meta
}

fn format_video_duration(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    let hours = total / 3600;
    let mins = (total % 3600) / 60;
    let rem = total % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{rem:02}")
    } else {
        format!("{mins}:{rem:02}")
    }
}

struct FfmpegContactSheetView {
    tex_name: String,
    pending: Option<Arc<egui::ColorImage>>,
    texture: Option<egui::TextureHandle>,
    canvas: ImageCanvasState,
    source_dims: (u32, u32),
    chips: Vec<MetadataChip>,
    copy_payload: String,
}

impl RenderedView for FfmpegContactSheetView {
    fn renderer_id(&self) -> &str {
        "builtin.ffmpeg_contact_sheet"
    }

    fn label(&self) -> &str {
        "Contact Sheet"
    }

    fn capabilities(&self) -> ViewCapabilities {
        ViewCapabilities {
            searchable: false,
            copyable: true,
            zoomable: true,
            wrappable: false,
        }
    }

    fn on_command(&mut self, cmd: ViewCommand, ctx: &egui::Context) {
        match cmd {
            ViewCommand::ResetZoom => {
                self.canvas.reset();
                self.canvas.reset_orientation();
            }
            ViewCommand::Copy => {
                ctx.copy_text(self.copy_payload.clone());
            }
            ViewCommand::Find(_) | ViewCommand::ToggleWrap => {}
        }
    }

    fn metadata_chips(&self) -> Vec<MetadataChip> {
        self.chips.clone()
    }

    fn ui(&mut self, ui: &mut egui::Ui, _actions: &mut Vec<ShellAction>) {
        if self.texture.is_none() {
            if let Some(img) = self.pending.take() {
                self.texture = Some(ui.ctx().load_texture(
                    self.tex_name.clone(),
                    egui::ImageData::Color(img),
                    page_view::SAMPLING,
                ));
            }
        }
        if let Some(tex) = &self.texture {
            visual::show(ui, tex, &mut self.canvas, Some(self.source_dims));
        } else {
            ui.weak("No contact-sheet image available.");
        }
    }
}

/// Universal paged hexadecimal & ASCII/UTF-8 byte inspector.
///
/// Always scores `Some(10)` for EVERY file regardless of size or profile,
/// guaranteeing every file in `RendererRegistry::standard()` has a working fallback view.
pub struct HexFallbackRenderer {
    descriptor: RendererDescriptor,
}

impl HexFallbackRenderer {
    pub fn new() -> Self {
        Self {
            descriptor: RendererDescriptor::builtin(
                "builtin.hex",
                "Hex",
                RendererGroup::Binary,
                10,
                None,
                true,
                "Paged hexadecimal, ASCII, and decoded byte inspector",
            ),
        }
    }
}

impl Default for HexFallbackRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl FileRenderer for HexFallbackRenderer {
    fn descriptor(&self) -> &RendererDescriptor {
        &self.descriptor
    }

    fn score(&self, _probe: &FileProbe, _profile: RenderProfile) -> Option<i16> {
        Some(10)
    }

    fn render(&self, input: &RenderInput) -> Result<Box<dyn RenderedView>, String> {
        let source = if let Some(buf) = &input.bytes {
            HexSource::Memory(Arc::clone(buf))
        } else if let Some(path) = &input.path {
            let file = File::open(path).map_err(|e| format!("Could not open file for hex view: {e}"))?;
            let len = file
                .metadata()
                .map_err(|e| format!("Could not read file metadata: {e}"))?
                .len();
            HexSource::File {
                file: Arc::new(file),
                len,
            }
        } else {
            return Err("No file path or byte buffer available for Hex view.".into());
        };
        let view = HexFallbackView::new(source)?;
        Ok(Box::new(view))
    }
}

enum HexSource {
    Memory(Arc<[u8]>),
    File { file: Arc<File>, len: u64 },
}

impl HexSource {
    fn len(&self) -> u64 {
        match self {
            Self::Memory(buf) => buf.len() as u64,
            Self::File { len, .. } => *len,
        }
    }

    fn read_at(&self, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        match self {
            Self::Memory(buf) => {
                let start = (offset as usize).min(buf.len());
                let end = start.saturating_add(length).min(buf.len());
                Ok(buf[start..end].to_vec())
            }
            Self::File { file, .. } => read_file_range(file, offset, length),
        }
    }
}

#[cfg(unix)]
fn read_file_range(file: &File, offset: u64, length: usize) -> Result<Vec<u8>, String> {
    let mut bytes = vec![0u8; length];
    let mut read = 0usize;
    while read < length {
        match file.read_at(&mut bytes[read..], offset + read as u64) {
            Ok(0) => break,
            Ok(n) => read += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    bytes.truncate(read);
    Ok(bytes)
}

#[cfg(not(unix))]
fn read_file_range(file: &File, offset: u64, length: usize) -> Result<Vec<u8>, String> {
    use std::io::{Seek, SeekFrom};
    let mut cloned = file.try_clone().map_err(|e| e.to_string())?;
    cloned
        .seek(SeekFrom::Start(offset))
        .map_err(|e| e.to_string())?;
    let mut bytes = Vec::with_capacity(length.min(4096));
    cloned
        .take(length as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}

struct HexRowFormatted {
    addr: String,
    hex: String,
    ascii: String,
}

struct HexFallbackView {
    source: HexSource,
    total_pages: u64,
    page_of_label: String,
    page_index: u64,
    bom: Vec<u8>,
    page_bytes: Vec<u8>,
    page_text: String,
    cached_offsets: String,
    cached_hex_col: String,
    cached_ascii_col: String,
    cached_range_label: String,
    cached_rows: Vec<HexRowFormatted>,
    cached_row_hits: Vec<bool>,
    cached_match_count: usize,
    cached_chips: Vec<MetadataChip>,
    show_text: bool,
    wrap_text: bool,
    find_query: String,
    last_error: Option<String>,
    prev_hud_rect: Option<Rect>,
}

impl HexFallbackView {
    fn new(source: HexSource) -> Result<Self, String> {
        let total_len = source.len();
        let total_pages = total_len.div_ceil(HEX_PAGE_BYTES).max(1);
        let bom = source.read_at(0, 3)?;
        let mut view = Self {
            source,
            total_pages,
            page_of_label: format!("of {total_pages}"),
            page_index: 0,
            bom,
            page_bytes: Vec::new(),
            page_text: String::new(),
            cached_offsets: String::new(),
            cached_hex_col: String::new(),
            cached_ascii_col: String::new(),
            cached_range_label: String::new(),
            cached_rows: Vec::new(),
            cached_row_hits: Vec::new(),
            cached_match_count: 0,
            cached_chips: Vec::with_capacity(3),
            show_text: false,
            wrap_text: false,
            find_query: String::new(),
            last_error: None,
            prev_hud_rect: None,
        };
        view.load_page(0)?;
        Ok(view)
    }

    fn load_page(&mut self, index: u64) -> Result<(), String> {
        let clamped = index.min(self.total_pages.saturating_sub(1));
        let offset = clamped * HEX_PAGE_BYTES;
        let mut raw = self.source.read_at(offset, HEX_PAGE_BYTES as usize + 3)?;
        let end = raw.len().min(HEX_PAGE_BYTES as usize);
        let text = decode_hex_page_text(&raw, end, clamped, &self.bom);
        raw.truncate(end);
        self.page_index = clamped;
        self.page_bytes = raw;
        self.page_text = text;
        self.last_error = None;
        self.rebuild_page_cache();
        self.recompute_search_and_chips();
        Ok(())
    }

    fn rebuild_page_cache(&mut self) {
        self.cached_offsets.clear();
        self.cached_hex_col.clear();
        self.cached_ascii_col.clear();
        self.cached_range_label.clear();
        self.cached_rows.clear();

        if self.page_bytes.is_empty() {
            return;
        }

        let rows = self.page_bytes.chunks(16).len();
        self.cached_offsets.reserve(rows * 9);
        self.cached_hex_col.reserve(rows * 50);
        self.cached_ascii_col.reserve(rows * 33);

        let base_addr = self.page_index * HEX_PAGE_BYTES;
        let end_addr = base_addr + self.page_bytes.len() as u64 - 1;
        let _ = write!(self.cached_range_label, "0x{base_addr:08X} – 0x{end_addr:08X}");

        for (row, chunk) in self.page_bytes.chunks(16).enumerate() {
            if row > 0 {
                self.cached_offsets.push('\n');
                self.cached_hex_col.push('\n');
                self.cached_ascii_col.push('\n');
            }
            let _ = write!(self.cached_offsets, "{:08X}", base_addr + (row * 16) as u64);
            for (i, &byte) in chunk.iter().enumerate() {
                if i == 8 {
                    self.cached_hex_col.push(' ');
                }
                self.cached_hex_col.push(HEX_UPPER[(byte >> 4) as usize] as char);
                self.cached_hex_col.push(HEX_UPPER[(byte & 0x0f) as usize] as char);
                self.cached_hex_col.push(' ');
                self.cached_ascii_col.push(
                    if byte == b' ' || byte.is_ascii_graphic() {
                        byte as char
                    } else {
                        '·'
                    },
                );
            }
        }
    }

    fn ensure_cached_rows(&mut self) {
        if !self.cached_rows.is_empty() || self.page_bytes.is_empty() {
            return;
        }
        let rows = self.page_bytes.chunks(16).len();
        self.cached_rows.reserve(rows);
        let base_addr = self.page_index * HEX_PAGE_BYTES;
        for (row, chunk) in self.page_bytes.chunks(16).enumerate() {
            let addr = format!("{:08X}", base_addr + (row * 16) as u64);
            let mut hex = String::with_capacity(49);
            let mut ascii = String::with_capacity(chunk.len() * 2);
            for i in 0..16 {
                if i == 8 {
                    hex.push(' ');
                }
                if let Some(&byte) = chunk.get(i) {
                    hex.push(HEX_UPPER[(byte >> 4) as usize] as char);
                    hex.push(HEX_UPPER[(byte & 0x0f) as usize] as char);
                    hex.push(' ');
                    ascii.push(if byte == b' ' || byte.is_ascii_graphic() {
                        byte as char
                    } else {
                        '·'
                    });
                } else {
                    hex.push_str("   ");
                }
            }
            self.cached_rows.push(HexRowFormatted { addr, hex, ascii });
        }
    }

    fn format_page_hex(&self) -> String {
        let rows = self.page_bytes.chunks(16).len();
        let mut out = String::with_capacity(rows * 94);
        let base_addr = self.page_index * HEX_PAGE_BYTES;
        for (row, chunk) in self.page_bytes.chunks(16).enumerate() {
            let addr = base_addr + (row * 16) as u64;
            let _ = write!(out, "{addr:08X}  ");
            for i in 0..16 {
                if i == 8 {
                    out.push(' ');
                }
                if let Some(&byte) = chunk.get(i) {
                    out.push(HEX_UPPER[(byte >> 4) as usize] as char);
                    out.push(HEX_UPPER[(byte & 0x0f) as usize] as char);
                    out.push(' ');
                } else {
                    out.push_str("   ");
                }
            }
            out.push(' ');
            for &byte in chunk {
                out.push(if byte == b' ' || byte.is_ascii_graphic() {
                    byte as char
                } else {
                    '·'
                });
            }
            out.push('\n');
        }
        out
    }

    fn recompute_search_and_chips(&mut self) {
        let query = self.find_query.trim();
        let rows = self.page_bytes.chunks(16).len();
        self.cached_row_hits.clear();
        self.cached_row_hits.resize(rows, false);
        self.cached_match_count = 0;

        if !query.is_empty() && rows > 0 {
            // 1. Hex byte-sequence search across the entire current page (crosses 16-byte row boundaries).
            if let Some(needle) = parse_hex_needle(query) {
                if !needle.is_empty() && self.page_bytes.len() >= needle.len() {
                    for pos in 0..=(self.page_bytes.len() - needle.len()) {
                        if self.page_bytes[pos..pos + needle.len()] == needle[..] {
                            let start_row = pos / 16;
                            let end_row = (pos + needle.len() - 1) / 16;
                            for hit in self
                                .cached_row_hits
                                .iter_mut()
                                .take(end_row + 1)
                                .skip(start_row)
                            {
                                *hit = true;
                            }
                        }
                    }
                }
            }
            // 2. Case-insensitive ASCII search across the entire current page,
            // including matches that straddle 16-byte row boundaries.
            let ascii_needle = query.to_ascii_lowercase();
            let needle_bytes = ascii_needle.as_bytes();
            if !needle_bytes.is_empty() && self.page_bytes.len() >= needle_bytes.len() {
                let mapped: Vec<u8> = self
                    .page_bytes
                    .iter()
                    .map(|&b| {
                        if b == b' ' || b.is_ascii_graphic() {
                            b.to_ascii_lowercase()
                        } else {
                            0
                        }
                    })
                    .collect();
                for pos in 0..=(mapped.len() - needle_bytes.len()) {
                    if mapped[pos..pos + needle_bytes.len()] == *needle_bytes {
                        let start_row = pos / 16;
                        let end_row = (pos + needle_bytes.len() - 1) / 16;
                        for hit in self
                            .cached_row_hits
                            .iter_mut()
                            .take(end_row + 1)
                            .skip(start_row)
                        {
                            *hit = true;
                        }
                    }
                }
            }
            self.cached_match_count = self.cached_row_hits.iter().filter(|&&m| m).count();
        }

        self.cached_chips.clear();
        self.cached_chips.push(MetadataChip::plain(format!(
            "Page {} / {}",
            self.page_index + 1,
            self.total_pages
        )));
        self.cached_chips.push(MetadataChip::plain("16 B/row"));
        if !query.is_empty() {
            let count = self.cached_match_count;
            self.cached_chips.push(MetadataChip::tinted(
                format!(
                    "{count} matching row{} (this page)",
                    if count == 1 { "" } else { "s" }
                ),
                if count > 0 {
                    theme::GREEN
                } else {
                    theme::ACCENT
                },
            ));
        }
    }
}

impl RenderedView for HexFallbackView {
    fn renderer_id(&self) -> &str {
        "builtin.hex"
    }

    fn label(&self) -> &str {
        "Hex"
    }

    fn capabilities(&self) -> ViewCapabilities {
        ViewCapabilities {
            searchable: true,
            copyable: true,
            zoomable: false,
            wrappable: true,
        }
    }

    fn on_command(&mut self, cmd: ViewCommand, ctx: &egui::Context) {
        match cmd {
            ViewCommand::Find(q) => {
                if self.find_query != q {
                    self.find_query = q;
                    self.recompute_search_and_chips();
                }
            }
            ViewCommand::Copy => {
                let text = if self.show_text {
                    self.page_text.clone()
                } else {
                    self.format_page_hex()
                };
                ctx.copy_text(text);
            }
            ViewCommand::ToggleWrap => self.wrap_text = !self.wrap_text,
            ViewCommand::ResetZoom => {}
        }
    }

    fn find_status(&self) -> Option<(usize, usize)> {
        if self.find_query.trim().is_empty() {
            return None;
        }
        Some((
            usize::from(self.cached_match_count > 0),
            self.cached_match_count,
        ))
    }

    fn metadata_chips(&self) -> Vec<MetadataChip> {
        self.cached_chips.clone()
    }

    fn ui(&mut self, ui: &mut egui::Ui, _actions: &mut Vec<ShellAction>) {
        let total = self.total_pages;
        let mut target = self.page_index + 1;
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;

        let panel_resp = egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(8)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                if let Some(err) = &self.last_error {
                    ui.label(RichText::new(err).color(p.ink(theme::ACCENT)));
                    ui.add_space(4.0);
                }
                if !self.find_query.trim().is_empty() && total > 1 {
                    ui.label(
                        RichText::new(format!(
                            "Page-local search · {} matching row{} on page {} of {total}",
                            self.cached_match_count,
                            if self.cached_match_count == 1 { "" } else { "s" },
                            self.page_index + 1
                        ))
                        .size(11.0_f32)
                        .color(p.muted),
                    );
                    ui.add_space(4.0);
                }
                egui::ScrollArea::both()
                    .id_salt(("builtin-hex", self.page_index, self.show_text))
                    .show(ui, |ui| {
                        if self.page_bytes.is_empty() {
                            ui.label(RichText::new("Empty file (0 bytes)").color(p.muted));
                            return;
                        }
                        if self.show_text {
                            let rich = RichText::new(&self.page_text).monospace().color(p.text);
                            let label = if self.wrap_text {
                                egui::Label::new(rich).wrap()
                            } else {
                                egui::Label::new(rich).wrap_mode(egui::TextWrapMode::Extend)
                            };
                            ui.add(label);
                            ui.add_space(38.0_f32);
                            return;
                        }

                        if self.cached_match_count == 0 {
                            // Fast 3-column bulk layout using page-cached strings
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 18.0;
                                for (header, body, color) in [
                                    ("Offset", self.cached_offsets.as_str(), p.accent),
                                    ("Bytes", self.cached_hex_col.as_str(), p.text),
                                    ("ASCII", self.cached_ascii_col.as_str(), p.muted),
                                ] {
                                    ui.vertical(|ui| {
                                        ui.label(design::caption(header, p.muted));
                                        ui.label(RichText::new(body).monospace().color(color));
                                    });
                                }
                            });
                        } else {
                            // Row-by-row highlighted layout using lazily cached row strings
                            self.ensure_cached_rows();
                            let hl_ink = p.ink_on(p.accent, p.selection);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 18.0;
                                ui.label(design::caption("Offset  ", p.muted));
                                ui.label(design::caption(
                                    "Bytes                                            ",
                                    p.muted,
                                ));
                                ui.label(design::caption("ASCII", p.muted));
                            });
                            for (row, formatted) in self.cached_rows.iter().enumerate() {
                                let hit = self.cached_row_hits.get(row).copied().unwrap_or(false);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 18.0;
                                    let mut off_rt = RichText::new(formatted.addr.as_str())
                                        .monospace()
                                        .color(if hit { hl_ink } else { p.accent });
                                    let mut hex_rt = RichText::new(formatted.hex.as_str())
                                        .monospace()
                                        .color(if hit { hl_ink } else { p.text });
                                    let mut asc_rt = RichText::new(formatted.ascii.as_str())
                                        .monospace()
                                        .color(if hit { hl_ink } else { p.muted });
                                    if hit {
                                        off_rt = off_rt.background_color(p.selection);
                                        hex_rt = hex_rt.background_color(p.selection);
                                        asc_rt = asc_rt.background_color(p.selection);
                                    }
                                    ui.label(off_rt);
                                    ui.label(hex_rt);
                                    ui.label(asc_rt);
                                });
                            }
                        }
                        ui.add_space(38.0_f32);
                    });
            });

        // Sleek compact floating bottom-center glass strip (replaces legacy inline top bar).
        let rect = panel_resp.response.rect;
        if rect.width() >= 180.0_f32 && rect.height() >= 64.0_f32 {
            let safe = super::shell::hud_safe_zones(ui.ctx());
            let inset = 10.0_f32;
            let hud_h = 26.0_f32;
            let br_reserve = if safe.bottom_right_width > 0.0_f32 {
                safe.bottom_right_width + 8.0_f32
            } else {
                0.0_f32
            };
            let right_limit =
                (rect.right() - inset - br_reserve).max(rect.left() + inset + 120.0_f32);
            let max_avail_w = (right_limit - (rect.left() + inset)).max(120.0_f32);
            let prev_w = self.prev_hud_rect.map(|r| r.width());
            let desired_w = prev_w.unwrap_or(320.0_f32).min(max_avail_w);
            let ideal_left = rect.center().x - desired_w * 0.5_f32;
            let left = if ideal_left + desired_w <= right_limit {
                ideal_left.max(rect.left() + inset)
            } else {
                (right_limit - desired_w).max(rect.left() + inset)
            };
            let hud_max = Rect::from_min_max(
                Pos2::new(left, rect.bottom() - inset - hud_h),
                Pos2::new(right_limit.max(left + 120.0_f32), rect.bottom() - inset),
            );
            let hud_bg = Color32::from_rgba_unmultiplied(
                p.header.r(),
                p.header.g(),
                p.header.b(),
                if dark { 228 } else { 238 },
            );
            let show_range = rect.width() >= 480.0_f32 && !self.cached_range_label.is_empty();
            let hud_resp = ui.scope_builder(
                egui::UiBuilder::new()
                    .id_salt("builtin-hex-floating-hud")
                    .max_rect(hud_max)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
                |ui| {
                    ui.set_clip_rect(rect.intersect(ui.clip_rect()));
                    egui::Frame::new()
                        .fill(hud_bg)
                        .stroke(Stroke::new(0.95_f32, p.border))
                        .corner_radius(egui::CornerRadius::same(13))
                        .inner_margin(egui::Margin::symmetric(8, 2))
                        .show(ui, |ui| {
                            ui.set_height(22.0_f32);
                            ui.spacing_mut().item_spacing.x = 4.0_f32;
                            ui.spacing_mut().button_padding = egui::vec2(5.0_f32, 1.0_f32);
                            ui.spacing_mut().interact_size.y = 20.0_f32;

                            if ui
                                .selectable_label(
                                    !self.show_text,
                                    RichText::new("Hex").size(11.0_f32),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.show_text = false;
                            }
                            if ui
                                .selectable_label(
                                    self.show_text,
                                    RichText::new("Text").size(11.0_f32),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.show_text = true;
                            }
                            ui.label(RichText::new("·").size(11.0_f32).color(p.muted));
                            if ui
                                .add_enabled(
                                    target > 1,
                                    egui::Button::new(RichText::new("‹").size(12.0_f32))
                                        .small()
                                        .frame(false),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("Previous page")
                                .clicked()
                            {
                                target -= 1;
                            }
                            ui.add(egui::DragValue::new(&mut target).range(1..=total));
                            ui.label(
                                RichText::new(self.page_of_label.as_str())
                                    .monospace()
                                    .size(10.5_f32)
                                    .color(p.muted),
                            );
                            if ui
                                .add_enabled(
                                    target < total,
                                    egui::Button::new(RichText::new("›").size(12.0_f32))
                                        .small()
                                        .frame(false),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("Next page")
                                .clicked()
                            {
                                target += 1;
                            }
                            if show_range {
                                ui.label(RichText::new("·").size(11.0_f32).color(p.muted));
                                ui.label(
                                    RichText::new(self.cached_range_label.as_str())
                                        .monospace()
                                        .size(10.5_f32)
                                        .color(p.muted),
                                );
                            }
                        })
                        .response
                        .rect
                },
            );
            let actual = hud_resp.inner;
            let shifted = prev_w.is_none_or(|w| (w - actual.width()).abs() > 0.5_f32);
            self.prev_hud_rect = Some(actual);
            if shifted {
                ui.ctx().request_repaint();
            }
        } else {
            self.prev_hud_rect = None;
        }

        if target - 1 != self.page_index {
            if let Err(err) = self.load_page(target - 1) {
                self.last_error = Some(err);
            }
        }
    }
}

fn parse_hex_needle(query: &str) -> Option<Vec<u8>> {
    let compact: String = query
        .chars()
        .filter(|c| !c.is_ascii_whitespace() && *c != ':' && *c != '-')
        .collect();
    let stripped = compact
        .strip_prefix("0x")
        .or_else(|| compact.strip_prefix("0X"))
        .unwrap_or(&compact);
    if stripped.len() < 2 || stripped.len() % 2 != 0 || !stripped.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = Vec::with_capacity(stripped.len() / 2);
    for pair in stripped.as_bytes().chunks_exact(2) {
        let s = std::str::from_utf8(pair).ok()?;
        out.push(u8::from_str_radix(s, 16).ok()?);
    }
    Some(out)
}

fn decode_hex_page_text(bytes: &[u8], end: usize, page: u64, bom: &[u8]) -> String {
    let little = bom.starts_with(&[0xff, 0xfe]);
    if little || bom.starts_with(&[0xfe, 0xff]) {
        let unit = |b: &[u8]| {
            if little {
                u16::from_le_bytes([b[0], b[1]])
            } else {
                u16::from_be_bytes([b[0], b[1]])
            }
        };
        let mut words: Vec<u16> = bytes[..end].chunks_exact(2).map(unit).collect();
        if matches!(words.last(), Some(0xd800..=0xdbff)) {
            if let Some(next) = bytes
                .get(end..end + 2)
                .map(unit)
                .filter(|v| (0xdc00..=0xdfff).contains(v))
            {
                words.push(next);
            }
        }
        let skip = usize::from(words.first().is_some_and(|n| {
            (page == 0 && *n == 0xfeff) || (page > 0 && (0xdc00..=0xdfff).contains(n))
        }));
        return String::from_utf16_lossy(&words[skip..]);
    }
    let start = if page == 0 && bom.starts_with(&[0xef, 0xbb, 0xbf]) {
        3
    } else if page > 0 {
        bytes[..end]
            .iter()
            .take(3)
            .take_while(|b| **b & 0xc0 == 0x80)
            .count()
    } else {
        0
    };
    let continuation = bytes[end..]
        .iter()
        .take_while(|b| **b & 0xc0 == 0x80)
        .count();
    String::from_utf8_lossy(&bytes[start.min(end)..end + continuation]).into_owned()
}

fn format_compact_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if (bytes as f64) < MIB {
        format!("{:.1} KiB", bytes as f64 / KIB)
    } else {
        format!("{:.2} MiB", bytes as f64 / MIB)
    }
}
