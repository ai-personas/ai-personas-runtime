//! Declarative sandboxed external renderer plugins and the universal paged
//! `HexFallbackRenderer`.
//!
//! External plugin manifests are discovered from `$PERSONAS_RENDERERS_DIR/*.json`
//! and `~/.config/personas-studio/renderers/*.json`. Each plugin executes inside
//! an isolated temporary directory with a cleared environment, Linux seccomp-BPF
//! network denial, its own process group, and a hard timeout kill.

use super::{
    decode_text_bytes, FileProbe, FileRenderer, MetadataChip, RenderInput, RenderProfile,
    RenderedView, RendererDescriptor, RendererGroup, RendererRegistry, ShellAction,
    ViewCapabilities, ViewCommand,
};
use crate::desktop::{data_view, design, document, theme};
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Stroke};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, Read};
#[cfg(unix)]
use std::os::unix::fs::{FileExt, PermissionsExt};
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

const MAX_MANIFEST_BYTES: u64 = 256 * 1024;
const DEFAULT_PLUGIN_MAX_INPUT_BYTES: u64 = 32 * 1024 * 1024;
const MAX_PLUGIN_OUTPUT_BYTES: u64 = 32 * 1024 * 1024;
const MAX_PLUGIN_DIAGNOSTIC_BYTES: usize = 16 * 1024;
const MAX_RASTER_PIXELS: u64 = 64 * 1024 * 1024;
const HEX_PAGE_BYTES: u64 = 1024;

thread_local! {
    static PLUGIN_DELEGATE_DEPTH: Cell<u32> = const { Cell::new(0) };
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
            Self::Json => "output.json",
            Self::Svg => "output.svg",
            Self::Png => "output.png",
        }
    }

    fn mime(self) -> &'static str {
        match self {
            Self::Text => "text/plain",
            Self::Markdown => "text/markdown",
            Self::Json => "application/json",
            Self::Svg => "image/svg+xml",
            Self::Png => "image/png",
        }
    }

    fn renderer_group(self) -> RendererGroup {
        match self {
            Self::Text => RendererGroup::Source,
            Self::Markdown => RendererGroup::Primary,
            Self::Json => RendererGroup::Structured,
            Self::Svg | Self::Png => RendererGroup::Visual,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Markdown => "Markdown",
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

/// Register the universal `HexFallbackRenderer` and all discovered external plugins.
pub fn register_discovered(reg: &mut RendererRegistry) {
    reg.register(Arc::new(HexFallbackRenderer::new()));
    for manifest in discover_manifests() {
        reg.register(Arc::new(ExternalPluginRenderer::new(manifest)));
    }
}

/// Discover valid plugin manifests from `$PERSONAS_RENDERERS_DIR` and
/// `~/.config/personas-studio/renderers`.
pub fn discover_manifests() -> Vec<ExternalPluginManifest> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(env_dir) = std::env::var_os("PERSONAS_RENDERERS_DIR") {
        if !env_dir.is_empty() {
            dirs.push(PathBuf::from(env_dir));
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        if !home.is_empty() {
            dirs.push(
                PathBuf::from(home)
                    .join(".config")
                    .join("personas-studio")
                    .join("renderers"),
            );
        }
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            let xdg_dir = PathBuf::from(xdg)
                .join("personas-studio")
                .join("renderers");
            if !dirs.iter().any(|d| d == &xdg_dir) {
                dirs.push(xdg_dir);
            }
        }
    }

    let mut seen_dirs: BTreeSet<PathBuf> = BTreeSet::new();
    let mut seen_ids: BTreeSet<String> = BTreeSet::new();
    let mut manifests: Vec<ExternalPluginManifest> = Vec::new();

    for dir in dirs {
        let key = std::fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        if !seen_dirs.insert(key) {
            continue;
        }
        for manifest in discover_manifests_in(&dir) {
            if seen_ids.insert(manifest.id.clone()) {
                manifests.push(manifest);
            }
        }
    }
    manifests
}

/// Discover valid `*.json` renderer plugin manifests inside a single directory.
/// Missing directories are silently skipped; malformed files are logged cleanly.
pub fn discover_manifests_in(dir: &Path) -> Vec<ExternalPluginManifest> {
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
        out.push(manifest);
    }
    out
}

pub struct ExternalPluginRenderer {
    manifest: ExternalPluginManifest,
    descriptor: RendererDescriptor,
}

impl ExternalPluginRenderer {
    pub fn new(manifest: ExternalPluginManifest) -> Self {
        let description = if manifest.description.trim().is_empty() {
            format!(
                "External {} plugin ({})",
                manifest.output_kind.label(),
                manifest.label
            )
        } else {
            manifest.description.clone()
        };
        let descriptor = RendererDescriptor {
            id: manifest.id.clone(),
            label: manifest.label.clone(),
            group: manifest.output_kind.renderer_group(),
            base_priority: manifest.priority,
            max_bytes: manifest.max_bytes.or(Some(DEFAULT_PLUGIN_MAX_INPUT_BYTES)),
            supports_inline: manifest.supports_inline,
            description,
        };
        Self {
            manifest,
            descriptor,
        }
    }

    pub fn manifest(&self) -> &ExternalPluginManifest {
        &self.manifest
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
        if !probe.declared_mime.is_empty() {
            let mime = probe.declared_mime.to_ascii_lowercase();
            if self.manifest.mime_prefixes.iter().any(|prefix| {
                let p = prefix.trim().to_ascii_lowercase();
                !p.is_empty() && mime.starts_with(&p)
            }) {
                return true;
            }
        }
        false
    }
}

impl FileRenderer for ExternalPluginRenderer {
    fn descriptor(&self) -> &RendererDescriptor {
        &self.descriptor
    }

    fn score(&self, probe: &FileProbe, profile: RenderProfile) -> Option<i16> {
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
        self.matches_probe(probe).then_some(self.manifest.priority)
    }

    fn render(&self, input: &RenderInput) -> Result<Box<dyn RenderedView>, String> {
        if PLUGIN_DELEGATE_DEPTH.with(|d| d.get()) > 0 {
            return Err("Nested external plugin invocation is suppressed.".into());
        }
        self.manifest.validate()?;

        let cap = self
            .descriptor
            .max_bytes
            .unwrap_or(DEFAULT_PLUGIN_MAX_INPUT_BYTES);
        let (bytes, truncated) = input.read_bytes_capped(cap)?;
        if truncated {
            return Err(format!(
                "Input exceeds plugin `{}` limit ({} bytes).",
                self.manifest.label, cap
            ));
        }

        let stage = tempfile::Builder::new()
            .prefix("personas-plugin-")
            .tempdir()
            .map_err(|e| format!("Could not create plugin sandbox directory: {e}"))?;

        let input_filename = sanitized_input_filename(&input.probe.ext);
        let input_path = stage.path().join(&input_filename);
        let output_path = stage.path().join(self.manifest.output_kind.output_filename());
        std::fs::write(&input_path, &bytes)
            .map_err(|e| format!("Could not stage plugin input: {e}"))?;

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
        )?;

        let output_bytes = if output_path.is_file() {
            read_file_capped(&output_path, MAX_PLUGIN_OUTPUT_BYTES)?
        } else if !used_output_placeholder && !stdout_bytes.is_empty() {
            stdout_bytes
        } else {
            return Err(format!(
                "Plugin `{}` completed without producing `{}`.",
                self.manifest.label,
                self.manifest.output_kind.output_filename()
            ));
        };

        let output_len = output_bytes.len();
        let derived_name = format!(
            "{}.{}",
            self.manifest.id.replace(['/', '\\'], "_"),
            self.manifest.output_kind.output_filename()
        );
        let derived = RenderInput::from_bytes(
            derived_name,
            output_bytes.clone(),
            Some(self.manifest.output_kind.mime()),
        );

        // Delegate to the highest-priority built-in view (`code` / `structured` / `visual`)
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
                    return Ok(Box::new(PluginDelegatingView {
                        renderer_id: self.descriptor.id.clone(),
                        label: self.descriptor.label.clone(),
                        output_kind: self.manifest.output_kind,
                        output_bytes_len: output_len,
                        inner,
                    }));
                }
            }
        }

        // Self-contained native fallback view when no matching built-in renderer claimed the output.
        PluginFallbackView::from_output(
            self.descriptor.id.clone(),
            self.descriptor.label.clone(),
            self.manifest.output_kind,
            output_bytes,
        )
        .map(|v| Box::new(v) as Box<dyn RenderedView>)
    }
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

fn minimal_safe_path() -> std::ffi::OsString {
    if let Some(raw) = std::env::var_os("PATH") {
        let safe: Vec<PathBuf> = std::env::split_paths(&raw)
            .filter(|dir| dir.is_absolute() && dir.is_dir())
            .collect();
        if !safe.is_empty() {
            if let Ok(joined) = std::env::join_paths(safe) {
                return joined;
            }
        }
    }
    std::ffi::OsString::from("/usr/local/bin:/usr/bin:/bin")
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn resolve_executable(program: &str) -> Result<PathBuf, String> {
    let candidate = Path::new(program);
    if candidate.is_absolute() {
        return is_executable_file(candidate)
            .then(|| candidate.to_path_buf())
            .ok_or_else(|| format!("Plugin executable `{program}` does not exist or is not executable."));
    }
    if program.contains('/') || program.contains('\\') {
        return Err(format!(
            "Plugin executable `{program}` must be an absolute path or a bare command name on PATH."
        ));
    }
    let path_env = minimal_safe_path();
    for dir in std::env::split_paths(&path_env).filter(|d| d.is_absolute()) {
        let full = dir.join(program);
        if is_executable_file(&full) {
            return Ok(std::fs::canonicalize(&full).unwrap_or(full));
        }
    }
    Err(format!("Plugin executable `{program}` was not found on PATH."))
}

#[cfg(target_os = "linux")]
fn deny_network(command: &mut Command) {
    let ins = |code: u16, jt, jf, k| libc::sock_filter { code, jt, jf, k };
    let ld = (libc::BPF_LD | libc::BPF_W | libc::BPF_ABS) as u16;
    let eq = (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16;
    let ret = (libc::BPF_RET | libc::BPF_K) as u16;
    let filter = [
        ins(ld, 0, 0, 0),
        ins(eq, 1, 0, libc::SYS_socket as u32),
        ins(eq, 0, 1, libc::SYS_connect as u32),
        ins(ret, 0, 0, libc::SECCOMP_RET_ERRNO | libc::EPERM as u32),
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
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    #[cfg(not(unix))]
    let _ = child.kill();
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
    let mut ring = vec![0u8; keep];
    let mut pos = 0usize;
    let mut wrapped = false;
    loop {
        let n = pipe.read(&mut ring[pos..])?;
        if n == 0 {
            break;
        }
        pos += n;
        if pos == keep {
            pos = 0;
            wrapped = true;
        }
    }
    let mut kept = Vec::with_capacity(if wrapped { keep } else { pos });
    if wrapped {
        kept.extend_from_slice(&ring[pos..]);
    }
    kept.extend_from_slice(&ring[..pos]);
    Ok(kept)
}

fn read_file_capped(path: &Path, max_bytes: u64) -> Result<Vec<u8>, String> {
    let mut file = File::open(path).map_err(|e| format!("Could not open plugin output: {e}"))?;
    let mut out = Vec::new();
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
) -> Result<Vec<u8>, String> {
    let mut command = Command::new(executable);
    command
        .args(args)
        .current_dir(sandbox_dir)
        .env_clear()
        .env("PATH", minimal_safe_path())
        .env("HOME", sandbox_dir)
        .env("TMPDIR", sandbox_dir)
        .env("XDG_CACHE_HOME", sandbox_dir)
        .env("LANG", "C.UTF-8")
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(unix)]
    command.process_group(0);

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

        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => {
                    if Instant::now() >= deadline {
                        kill_child_group(&mut child);
                        break Err(format!(
                            "Plugin `{label}` timed out after {}s.",
                            timeout.as_secs()
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(30));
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
    output_kind: PluginOutputKind,
    output_bytes_len: usize,
    inner: Box<dyn RenderedView>,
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

    fn metadata_chips(&self) -> Vec<MetadataChip> {
        let mut chips = vec![MetadataChip::tinted(
            format!("Plugin · {}", self.output_kind.label()),
            Color32::from_rgb(126, 178, 224),
        )];
        if self.output_bytes_len > 0 {
            chips.push(MetadataChip::plain(format!(
                "Output {}",
                format_compact_bytes(self.output_bytes_len as u64)
            )));
        }
        chips.extend(self.inner.metadata_chips());
        chips
    }

    fn ui(&mut self, ui: &mut egui::Ui, actions: &mut Vec<ShellAction>) {
        self.inner.ui(ui, actions);
    }
}

enum FallbackPayload {
    Text {
        text: String,
        find: String,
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
        image: egui::ColorImage,
        texture: Option<egui::TextureHandle>,
        dimensions: (usize, usize),
        zoom: f32,
        fit: bool,
    },
}

struct PluginFallbackView {
    renderer_id: String,
    label: String,
    output_kind: PluginOutputKind,
    payload: FallbackPayload,
}

impl PluginFallbackView {
    fn from_output(
        renderer_id: String,
        label: String,
        output_kind: PluginOutputKind,
        bytes: Vec<u8>,
    ) -> Result<Self, String> {
        let payload = match output_kind {
            PluginOutputKind::Text => {
                let text = decode_text_bytes(&bytes)
                    .unwrap_or_else(|| String::from_utf8_lossy(&bytes).into_owned());
                FallbackPayload::Text {
                    text,
                    find: String::new(),
                    wrap: false,
                }
            }
            PluginOutputKind::Markdown => {
                let text = decode_text_bytes(&bytes)
                    .unwrap_or_else(|| String::from_utf8_lossy(&bytes).into_owned());
                FallbackPayload::Markdown { text }
            }
            PluginOutputKind::Json => {
                let value: serde_json::Value = serde_json::from_slice(&bytes)
                    .map_err(|e| format!("Plugin returned invalid JSON: {e}"))?;
                let pretty = serde_json::to_string_pretty(&value)
                    .unwrap_or_else(|_| String::from_utf8_lossy(&bytes).into_owned());
                FallbackPayload::Json { value, pretty }
            }
            PluginOutputKind::Svg => {
                let preview = ai_personas::vector_preview::render(&bytes, 2.0, None)
                    .map_err(|e| format!("Plugin returned invalid SVG: {e}"))?;
                let pixmap = preview.pixels;
                let dims = (pixmap.width() as usize, pixmap.height() as usize);
                let image = egui::ColorImage::from_rgba_premultiplied(
                    [dims.0, dims.1],
                    pixmap.data(),
                );
                FallbackPayload::Image {
                    image,
                    texture: None,
                    dimensions: dims,
                    zoom: 1.0,
                    fit: true,
                }
            }
            PluginOutputKind::Png => {
                let decoded =
                    image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                        .map_err(|e| format!("Plugin returned invalid PNG: {e}"))?;
                let (w, h) = (decoded.width(), decoded.height());
                if u64::from(w) * u64::from(h) > MAX_RASTER_PIXELS {
                    return Err(format!(
                        "Plugin PNG dimensions {w} × {h} exceed preview budget."
                    ));
                }
                let rgba = decoded.to_rgba8();
                let dims = (rgba.width() as usize, rgba.height() as usize);
                let image =
                    egui::ColorImage::from_rgba_unmultiplied([dims.0, dims.1], rgba.as_raw());
                FallbackPayload::Image {
                    image,
                    texture: None,
                    dimensions: dims,
                    zoom: 1.0,
                    fit: true,
                }
            }
        };
        Ok(Self {
            renderer_id,
            label,
            output_kind,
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
            (FallbackPayload::Text { find, .. }, ViewCommand::Find(q)) => *find = q,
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
        let mut chips = vec![MetadataChip::tinted(
            format!("Plugin · {}", self.output_kind.label()),
            Color32::from_rgb(126, 178, 224),
        )];
        match &self.payload {
            FallbackPayload::Text { text, .. } | FallbackPayload::Markdown { text } => {
                chips.push(MetadataChip::plain(format!("{} lines", text.lines().count())));
            }
            FallbackPayload::Json { .. } => {
                chips.push(MetadataChip::plain("JSON tree"));
            }
            FallbackPayload::Image { dimensions, .. } => {
                chips.push(MetadataChip::plain(format!(
                    "{} × {} px",
                    dimensions.0, dimensions.1
                )));
            }
        }
        chips
    }

    fn ui(&mut self, ui: &mut egui::Ui, _actions: &mut Vec<ShellAction>) {
        let p = theme::palette(ui);
        match &mut self.payload {
            FallbackPayload::Text { text, find, wrap } => {
                egui::ScrollArea::both()
                    .id_salt(("plugin-text", &self.renderer_id))
                    .show(ui, |ui| {
                        if find.trim().is_empty() && !*wrap {
                            document::code(ui, text, "");
                        } else {
                            let needle = find.trim().to_ascii_lowercase();
                            for line in text.lines() {
                                let matched =
                                    !needle.is_empty() && line.to_ascii_lowercase().contains(&needle);
                                let rich = if matched {
                                    RichText::new(line)
                                        .monospace()
                                        .background_color(p.selection)
                                        .color(p.ink_on(p.accent, p.selection))
                                } else {
                                    RichText::new(line).monospace().color(p.text)
                                };
                                let label = if *wrap {
                                    egui::Label::new(rich).wrap()
                                } else {
                                    egui::Label::new(rich).wrap_mode(egui::TextWrapMode::Extend)
                                };
                                ui.add(label);
                            }
                        }
                    });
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
                image,
                texture,
                dimensions,
                zoom,
                fit,
            } => {
                let tex = texture.get_or_insert_with(|| {
                    ui.ctx().load_texture(
                        format!("plugin-img-{}", self.renderer_id),
                        image.clone(),
                        egui::TextureOptions::LINEAR,
                    )
                });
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
                    ui.weak(format!("{} × {} px", dimensions.0, dimensions.1));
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

struct HexFallbackView {
    source: HexSource,
    total_len: u64,
    page_index: u64,
    bom: Vec<u8>,
    page_bytes: Vec<u8>,
    page_text: String,
    show_text: bool,
    wrap_text: bool,
    find_query: String,
    last_error: Option<String>,
}

impl HexFallbackView {
    fn new(source: HexSource) -> Result<Self, String> {
        let total_len = source.len();
        let bom = source.read_at(0, 3)?;
        let mut view = Self {
            source,
            total_len,
            page_index: 0,
            bom,
            page_bytes: Vec::new(),
            page_text: String::new(),
            show_text: false,
            wrap_text: false,
            find_query: String::new(),
            last_error: None,
        };
        view.load_page(0)?;
        Ok(view)
    }

    fn total_pages(&self) -> u64 {
        self.total_len.div_ceil(HEX_PAGE_BYTES).max(1)
    }

    fn load_page(&mut self, index: u64) -> Result<(), String> {
        let clamped = index.min(self.total_pages().saturating_sub(1));
        let offset = clamped * HEX_PAGE_BYTES;
        let mut raw = self.source.read_at(offset, HEX_PAGE_BYTES as usize + 3)?;
        let end = raw.len().min(HEX_PAGE_BYTES as usize);
        let text = decode_hex_page_text(&raw, end, clamped, &self.bom);
        raw.truncate(end);
        self.page_index = clamped;
        self.page_bytes = raw;
        self.page_text = text;
        self.last_error = None;
        Ok(())
    }

    fn format_page_hex(&self) -> String {
        let mut out = String::new();
        for (row, chunk) in self.page_bytes.chunks(16).enumerate() {
            let addr = self.page_index * HEX_PAGE_BYTES + (row * 16) as u64;
            let _ = write!(out, "{addr:08X}  ");
            for i in 0..16 {
                if i == 8 {
                    out.push(' ');
                }
                if let Some(&byte) = chunk.get(i) {
                    let _ = write!(out, "{byte:02X} ");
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

    fn matching_rows(&self) -> Vec<bool> {
        let query = self.find_query.trim();
        let rows = self.page_bytes.chunks(16).len();
        if query.is_empty() {
            return vec![false; rows];
        }
        let hex_needle = parse_hex_needle(query);
        let ascii_needle = query.to_ascii_lowercase();
        let mut hits = vec![false; rows];
        if let Some(needle) = hex_needle {
            if !needle.is_empty() && self.page_bytes.len() >= needle.len() {
                for pos in 0..=(self.page_bytes.len() - needle.len()) {
                    if self.page_bytes[pos..pos + needle.len()] == needle[..] {
                        let start_row = pos / 16;
                        let end_row = (pos + needle.len() - 1) / 16;
                        for hit in hits.iter_mut().take(end_row + 1).skip(start_row) {
                            *hit = true;
                        }
                    }
                }
            }
        }
        for (row, chunk) in self.page_bytes.chunks(16).enumerate() {
            if hits[row] {
                continue;
            }
            let ascii: String = chunk
                .iter()
                .map(|&b| {
                    if b == b' ' || b.is_ascii_graphic() {
                        (b as char).to_ascii_lowercase()
                    } else {
                        '.'
                    }
                })
                .collect();
            if ascii.contains(&ascii_needle) {
                hits[row] = true;
            }
        }
        hits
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
            ViewCommand::Find(q) => self.find_query = q,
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

    fn metadata_chips(&self) -> Vec<MetadataChip> {
        let mut chips = vec![
            MetadataChip::plain(format!(
                "Page {} / {}",
                self.page_index + 1,
                self.total_pages()
            )),
            MetadataChip::plain("16 B/row"),
        ];
        if !self.find_query.trim().is_empty() {
            let count = self.matching_rows().into_iter().filter(|&m| m).count();
            chips.push(MetadataChip::tinted(
                format!("{count} matching row{}", if count == 1 { "" } else { "s" }),
                if count > 0 {
                    theme::GREEN
                } else {
                    theme::ACCENT
                },
            ));
        }
        chips
    }

    fn ui(&mut self, ui: &mut egui::Ui, _actions: &mut Vec<ShellAction>) {
        let total = self.total_pages();
        let mut target = self.page_index + 1;
        let p = theme::palette(ui);

        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.show_text, false, "Hexadecimal");
            ui.selectable_value(&mut self.show_text, true, "Text");
            ui.separator();
            if ui
                .add_enabled(target > 1, egui::Button::new("Previous").small())
                .clicked()
            {
                target -= 1;
            }
            ui.label(RichText::new("Page").size(theme::SMALL_TEXT).color(p.muted));
            ui.add(egui::DragValue::new(&mut target).range(1..=total));
            ui.label(
                RichText::new(format!("of {total}"))
                    .size(theme::SMALL_TEXT)
                    .color(p.muted),
            );
            if ui
                .add_enabled(target < total, egui::Button::new("Next").small())
                .clicked()
            {
                target += 1;
            }
            if !self.page_bytes.is_empty() {
                let start = self.page_index * HEX_PAGE_BYTES;
                let end = start + self.page_bytes.len() as u64 - 1;
                ui.separator();
                ui.label(
                    RichText::new(format!("0x{start:08X} – 0x{end:08X}"))
                        .monospace()
                        .size(theme::SMALL_TEXT)
                        .color(p.muted),
                );
            }
        });

        if target - 1 != self.page_index {
            if let Err(err) = self.load_page(target - 1) {
                self.last_error = Some(err);
            }
        }

        if let Some(err) = &self.last_error {
            ui.add_space(4.0);
            ui.label(RichText::new(err).color(p.ink(theme::ACCENT)));
        }

        ui.add_space(6.0);
        egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(8)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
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
                            return;
                        }

                        let row_hits = self.matching_rows();
                        let any_hits = row_hits.iter().any(|&h| h);
                        if !any_hits {
                            // Fast 3-column bulk layout matching byte_view.rs
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 18.0;
                                let mut offsets = String::new();
                                let mut hex_col = String::new();
                                let mut ascii_col = String::new();
                                for (row, chunk) in self.page_bytes.chunks(16).enumerate() {
                                    let _ = writeln!(
                                        offsets,
                                        "{:08X}",
                                        self.page_index * HEX_PAGE_BYTES + (row * 16) as u64
                                    );
                                    for (i, &byte) in chunk.iter().enumerate() {
                                        if i == 8 {
                                            hex_col.push(' ');
                                        }
                                        let _ = write!(hex_col, "{byte:02X} ");
                                        ascii_col.push(
                                            if byte == b' ' || byte.is_ascii_graphic() {
                                                byte as char
                                            } else {
                                                '·'
                                            },
                                        );
                                    }
                                    hex_col.push('\n');
                                    ascii_col.push('\n');
                                }
                                for (header, body, color) in [
                                    ("Offset", offsets, p.accent),
                                    ("Bytes", hex_col, p.text),
                                    ("ASCII", ascii_col, p.muted),
                                ] {
                                    ui.vertical(|ui| {
                                        ui.label(design::caption(header, p.muted));
                                        ui.label(
                                            RichText::new(body.trim_end_matches('\n'))
                                                .monospace()
                                                .color(color),
                                        );
                                    });
                                }
                            });
                        } else {
                            // Row-by-row highlighted layout when search matches exist on this page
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
                            for (row, chunk) in self.page_bytes.chunks(16).enumerate() {
                                let hit = row_hits.get(row).copied().unwrap_or(false);
                                let addr = format!(
                                    "{:08X}",
                                    self.page_index * HEX_PAGE_BYTES + (row * 16) as u64
                                );
                                let mut hex_line = String::with_capacity(50);
                                let mut ascii_line = String::with_capacity(16);
                                for i in 0..16 {
                                    if i == 8 {
                                        hex_line.push(' ');
                                    }
                                    if let Some(&byte) = chunk.get(i) {
                                        let _ = write!(hex_line, "{byte:02X} ");
                                        ascii_line.push(
                                            if byte == b' ' || byte.is_ascii_graphic() {
                                                byte as char
                                            } else {
                                                '·'
                                            },
                                        );
                                    } else {
                                        hex_line.push_str("   ");
                                    }
                                }
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 18.0;
                                    let mut off_rt = RichText::new(addr)
                                        .monospace()
                                        .color(if hit { hl_ink } else { p.accent });
                                    let mut hex_rt = RichText::new(hex_line)
                                        .monospace()
                                        .color(if hit { hl_ink } else { p.text });
                                    let mut asc_rt = RichText::new(ascii_line)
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
                    });
            });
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
