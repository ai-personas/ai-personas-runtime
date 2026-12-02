//! Run local production tools in a scratch tree or a continuing shared project.
//! The accepted outbox operation owns dispatch. Receipts keep output bytes
//! separate from their later registration, qualification and delivery.
use super::{check_run_paths, content, store_output_bytes, Origin};
use crate::neural::{failure, now, store, workspace, Result};
mod receiving;
mod launch;
pub use receiving::Receiving;
pub(in crate::neural) use receiving::{latest as latest_receiving_checks, publish as publish_receiving_check};
pub(in crate::neural) use receiving::notice as receiving_notice;
pub(in crate::neural) use launch::receiving_launcher;
use rusqlite::Connection;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{CString, OsString},
    fs::File,
    io::{ErrorKind, Read, Seek, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{OpenOptionsExt, PermissionsExt},
        process::{CommandExt, ExitStatusExt},
    },
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

const DEFAULT_EXCERPT_BYTES: usize = 2048;
const MAX_INLINE_STREAM_BYTES: usize = 24_576;
const WORKSPACE_BIN_DIRS: &[&str] = &[
    ".bin",
    ".venv/bin",
    ".local/bin",
    ".local/usr/bin",
    "node_modules/.bin",
];
const WORKSPACE_LIB_DIRS: &[&str] = &[
    ".lib",
    ".local/lib",
    ".local/lib64",
    ".local/usr/lib",
    ".local/usr/lib64",
];
const MAX_WORKSPACE_LIB_DIRS: usize = 32;

fn canonical_workspace_dir(workspace_root: &Path, relative: &str) -> Option<PathBuf> {
    let candidate = workspace_root.join(relative);
    if !candidate.is_dir() {
        return None;
    }
    let canonical = candidate.canonicalize().ok()?;
    (canonical.is_dir() && canonical.starts_with(workspace_root)).then_some(canonical)
}

fn is_multiarch_lib_dir(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.contains("-linux-") || name.contains("-gnu"))
}

fn contains_shared_lib_file(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.filter_map(|entry| entry.ok()).any(|entry| {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            return false;
        };
        let is_shared_lib =
            name.ends_with(".so") || name.contains(".so.") || name.ends_with(".dylib");
        is_shared_lib && entry.path().is_file()
    })
}

fn collect_workspace_lib_dirs(workspace_root: &Path) -> Vec<PathBuf> {
    let mut base_dirs = Vec::new();
    let mut lib_paths = Vec::new();
    let mut seen_libs = BTreeSet::new();
    for &rel in WORKSPACE_LIB_DIRS {
        if lib_paths.len() >= MAX_WORKSPACE_LIB_DIRS {
            break;
        }
        if let Some(dir) = canonical_workspace_dir(workspace_root, rel) {
            if seen_libs.insert(dir.clone()) {
                base_dirs.push(dir.clone());
                lib_paths.push(dir);
            }
        }
    }
    let mut multiarch_subdirs = Vec::new();
    let mut other_subdirs = Vec::new();
    for dir in base_dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut dir_multiarch = Vec::new();
        let mut dir_other = Vec::new();
        for entry in entries.filter_map(|entry| entry.ok()) {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Ok(canonical) = path.canonicalize() else {
                continue;
            };
            if !canonical.is_dir() || !canonical.starts_with(workspace_root) {
                continue;
            }
            if is_multiarch_lib_dir(&path) || is_multiarch_lib_dir(&canonical) {
                dir_multiarch.push(canonical);
            } else if contains_shared_lib_file(&canonical) {
                dir_other.push(canonical);
            }
        }
        dir_multiarch.sort();
        dir_other.sort();
        multiarch_subdirs.extend(dir_multiarch);
        other_subdirs.extend(dir_other);
    }
    for sub in multiarch_subdirs.into_iter().chain(other_subdirs) {
        if lib_paths.len() >= MAX_WORKSPACE_LIB_DIRS {
            break;
        }
        if seen_libs.insert(sub.clone()) {
            lib_paths.push(sub);
        }
    }
    lib_paths
}

fn collect_workspace_python_site_dirs(workspace_root: &Path) -> Vec<PathBuf> {
    const PYTHON_LIB_BASES: &[&str] = &[
        ".local/lib",
        ".local/lib64",
        ".local/usr/lib",
        ".local/usr/lib64",
    ];
    let mut seen_bases = BTreeSet::new();
    let mut seen_pkg_dirs = BTreeSet::new();
    let mut pkg_paths = Vec::new();
    for &rel in PYTHON_LIB_BASES {
        let Some(base) = canonical_workspace_dir(workspace_root, rel) else {
            continue;
        };
        if !seen_bases.insert(base.clone()) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&base) else {
            continue;
        };
        let mut py_dirs: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| {
                let file_name = entry.file_name();
                let name = file_name.to_str()?;
                if !name.starts_with("python") {
                    return None;
                }
                let path = entry.path();
                if !path.is_dir() {
                    return None;
                }
                let canonical = path.canonicalize().ok()?;
                (canonical.is_dir() && canonical.starts_with(workspace_root)).then_some(canonical)
            })
            .collect();
        py_dirs.sort();
        for py_dir in py_dirs {
            for pkg_subdir in ["site-packages", "dist-packages"] {
                let candidate = py_dir.join(pkg_subdir);
                if !candidate.is_dir() {
                    continue;
                }
                if let Ok(canonical) = candidate.canonicalize() {
                    if canonical.is_dir()
                        && canonical.starts_with(workspace_root)
                        && seen_pkg_dirs.insert(canonical.clone())
                    {
                        pkg_paths.push(canonical);
                    }
                }
            }
        }
    }
    pkg_paths
}

fn set_env_var(environment: &mut Vec<(OsString, OsString)>, key: &str, value: OsString) {
    if let Some((_, existing)) = environment.iter_mut().find(|(k, _)| k == key) {
        *existing = value;
    } else {
        environment.push((OsString::from(key), value));
        environment.sort();
    }
}

fn set_env_var_default(environment: &mut Vec<(OsString, OsString)>, key: &str, value: OsString) {
    if !environment.iter().any(|(k, _)| k == key) {
        set_env_var(environment, key, value);
    }
}

fn set_env_var_default_ci(
    environment: &mut Vec<(OsString, OsString)>,
    key: &str,
    value: OsString,
) {
    if !environment
        .iter()
        .any(|(k, _)| k.to_str().is_some_and(|s| s.eq_ignore_ascii_case(key)))
    {
        set_env_var(environment, key, value);
    }
}

fn is_dir_writable(path: &Path) -> bool {
    let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    path.is_dir() && unsafe { libc::access(c_path.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
}

fn host_home_dir(environment: &[(OsString, OsString)]) -> Option<PathBuf> {
    environment
        .iter()
        .find(|(k, _)| k == "HOME")
        .map(|(_, v)| PathBuf::from(v))
        .filter(|p| !p.as_os_str().is_empty())
}

fn host_dir_writable(environment: &[(OsString, OsString)], subdir: &str) -> bool {
    let Some(home) = host_home_dir(environment) else {
        return false;
    };
    let dir = home.join(subdir);
    if dir.symlink_metadata().is_ok() {
        is_dir_writable(&dir)
    } else {
        is_dir_writable(&home)
    }
}

fn prepend_env_paths(
    environment: &mut Vec<(OsString, OsString)>,
    key: &str,
    prefix: &[PathBuf],
) {
    if prefix.is_empty() {
        return;
    }
    let existing = environment
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.clone());
    let tail: Vec<PathBuf> = existing
        .as_deref()
        .filter(|current| !current.is_empty())
        .map(|current| {
            std::env::split_paths(current)
                .filter(|path| !prefix.contains(path))
                .collect()
        })
        .unwrap_or_default();
    if let Ok(new_value) = std::env::join_paths(prefix.iter().cloned().chain(tail)) {
        set_env_var(environment, key, new_value);
    }
}

fn append_env_path_if_missing(
    environment: &mut Vec<(OsString, OsString)>,
    key: &str,
    suffix: &Path,
) {
    let mut paths: Vec<PathBuf> = environment
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_os_str())
        .filter(|current| !current.is_empty())
        .map(|current| std::env::split_paths(current).collect())
        .unwrap_or_default();
    let canonical_suffix = suffix.canonicalize().ok();
    let already_present = paths.iter().any(|existing| {
        existing.as_path() == suffix
            || canonical_suffix
                .as_ref()
                .is_some_and(|canon| existing.canonicalize().ok().as_ref() == Some(canon))
    });
    if already_present {
        return;
    }
    paths.push(suffix.to_path_buf());
    if let Ok(new_value) = std::env::join_paths(paths) {
        set_env_var(environment, key, new_value);
    }
}

fn utf8_floor_boundary(text: &str, max_index: usize) -> usize {
    let mut end = max_index.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    end
}

fn utf8_ceil_boundary(text: &str, min_index: usize) -> usize {
    let mut start = min_index.min(text.len());
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    start
}

struct TruncatedText {
    text: String,
    head_end: usize,
    tail_start: usize,
    omitted_bytes: usize,
}

fn truncate_head_tail(text: &str, max_bytes: usize) -> Option<TruncatedText> {
    if text.len() <= max_bytes {
        return None;
    }
    let max_marker_len = format!("\n... [truncated {} bytes] ...\n", text.len()).len();
    let content_budget = max_bytes.saturating_sub(max_marker_len);
    let head_budget = content_budget / 4;
    let tail_budget = content_budget.saturating_sub(head_budget);
    let head_end = utf8_floor_boundary(text, head_budget);
    let tail_start = utf8_ceil_boundary(text, text.len().saturating_sub(tail_budget))
        .max(head_end);
    let omitted_bytes = tail_start.saturating_sub(head_end);
    let marker = format!("\n... [truncated {omitted_bytes} bytes] ...\n");
    let mut out = String::with_capacity(head_end + marker.len() + (text.len() - tail_start));
    out.push_str(&text[..head_end]);
    out.push_str(&marker);
    out.push_str(&text[tail_start..]);
    Some(TruncatedText {
        text: out,
        head_end,
        tail_start,
        omitted_bytes,
    })
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Run {
    /// Executable name on PATH (including workspace tool dirs in workspace mode) or path; arguments are literal (not shell syntax).
    pub program: String,
    /// `workspace` runs in the shared project (edits persist; wires workspace-installed tools, venv, libs, and local install prefixes); `scratch` (default) runs isolated with exact staged files only.
    #[serde(default, skip_serializing_if = "Directory::is_scratch")]
    pub directory: Directory,
    /// Receiving check in fresh scratch with exact issued files only; do not combine with files, stdin, stdin_text, or directory:workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receiving: Option<Receiving>,
    #[serde(default)]
    pub arguments: Vec<String>,
    /// Relative paths mapped to exact asset revisions or byte objects (workspace mode never overwrites differing files).
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    /// Required relative regular files to capture after exit; missing files set success=false.
    #[serde(default)]
    pub outputs: Vec<String>,
    /// Optional relative regular files to capture if present after exit without failing success if absent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs_optional: Vec<String>,
    /// Exact asset revision or byte object for stdin.
    #[serde(default)]
    pub stdin: Option<String>,
    /// Inline UTF-8 text for stdin when `stdin` is omitted (e.g. scripts via `python3 -`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdin_text: Option<String>,
    /// Streams to include inline as UTF-8 text (capped at 24 KiB head+tail; full stream is always retained as an object).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub return_text: BTreeSet<Stream>,
    /// Optional process deadline in seconds; omit for no deadline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_seconds: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Directory {
    #[default]
    Scratch,
    Workspace,
}

impl Directory {
    fn is_scratch(&self) -> bool {
        *self == Self::Scratch
    }
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Stream {
    Stdout,
    Stderr,
}

impl Run {
    pub(in crate::neural) fn project_inputs(&self, db: &Connection) -> Result<BTreeMap<String, String>> {
        if let Some(subject) = &self.receiving {
            if self.directory != Directory::Scratch
                || !self.files.is_empty()
                || self.stdin.is_some()
                || self.stdin_text.is_some()
            {
                let mut conflicts = Vec::new();
                if self.directory != Directory::Scratch { conflicts.push("directory:workspace"); }
                if !self.files.is_empty() { conflicts.push("files"); }
                if self.stdin.is_some() { conflicts.push("stdin"); }
                if self.stdin_text.is_some() { conflicts.push("stdin_text"); }
                return Err(failure(format!("A receiving check starts in scratch with only the issued files. Conflicting inputs: {}. Omit files, stdin, and stdin_text and use directory:scratch. For additional retained inputs, omit receiving and use an ordinary scratch run, or include the needed files in the issued assembly. Dependencies are not loaded implicitly. Pass inline check scripts via arguments (e.g. python3 -c ...) instead of stdin_text.", conflicts.join(", "))));
            }
            subject.files(db)
        } else {
            Ok(self.files.clone())
        }
    }

    pub(crate) fn validated_inputs(&self, db: &Connection) -> Result<BTreeMap<String, String>> {
        if self.program.trim().is_empty() || self.program.contains('\0') {
            return Err(failure("Name the local executable to run"));
        }
        if self.timeout_seconds == Some(0) {
            return Err(failure(
                "Choose a positive timeout_seconds or omit the deadline",
            ));
        }
        if self.stdin.is_some() && self.stdin_text.is_some() {
            return Err(failure("Specify either stdin or stdin_text, not both"));
        }
        let files = self.project_inputs(db)?;
        let all_outputs: Vec<String> = self
            .outputs
            .iter()
            .chain(&self.outputs_optional)
            .cloned()
            .collect();
        check_run_paths(&self.arguments, &files, &all_outputs)?;
        for reference in files.values().chain(&self.stdin) {
            workspace::byte_digest(db, reference)?;
        }
        Ok(files)
    }
}

fn read_stream(mut file: File) -> Result<Vec<u8>> {
    let end = file.metadata()?.len();
    file.rewind()?;
    let mut bytes = Vec::new();
    file.take(end).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != end {
        return Err(failure("Output changed while capturing the observed range"));
    }
    Ok(bytes)
}

fn stream(db: &Connection, bytes: &[u8]) -> Result<Value> {
    let mut v = store_output_bytes(db, bytes)?;
    if let Ok(text) = std::str::from_utf8(bytes) {
        match truncate_head_tail(text, DEFAULT_EXCERPT_BYTES) {
            Some(truncated) => {
                v["excerpt"] = json!(truncated.text);
                v["excerpt_complete"] = json!(false);
            }
            None => {
                v["excerpt"] = json!(text);
                v["excerpt_complete"] = json!(true);
            }
        }
    }
    Ok(v)
}

/// Render only the actor's selected streams into the *following input*. The
/// immutable execution receipt retains the intent and byte objects, not a
/// second copy of every log. This projection never dispatches the command.
pub(crate) fn project_streams(db: &Connection, result: &mut Value) -> Result<()> {
    let run = &mut result["result"];
    if run["format"] != "local-project-run-v1" {
        return Ok(());
    }
    let selected: BTreeSet<Stream> = run["intent"]
        .get("return_text")
        .map(|v| serde_json::from_value(v.clone()))
        .transpose()?
        .unwrap_or_default();
    for mode in selected {
        let name = match mode {
            Stream::Stdout => "stdout",
            Stream::Stderr => "stderr",
        };
        let observed = &mut run[name];
        let object_ref = observed["object"]
            .as_str()
            .ok_or_else(|| failure("Missing local stream reference"))?
            .to_owned();
        let reference = object_ref
            .strip_prefix("object:")
            .ok_or_else(|| failure("Missing local stream reference"))?;
        let bytes = store::bytes(db, reference)?;
        let length = bytes.len();
        if observed["bytes"].as_u64() != Some(length as u64) {
            return Err(failure(
                "Local stream length differs from the execution receipt",
            ));
        }
        match String::from_utf8(bytes) {
            Ok(text) => match truncate_head_tail(&text, MAX_INLINE_STREAM_BYTES) {
                Some(truncated) => {
                    *observed = json!({
                        "object": object_ref,
                        "bytes": length,
                        "head_range": [0, truncated.head_end],
                        "tail_range": [truncated.tail_start, length],
                        "text": truncated.text,
                        "truncated": true,
                        "omitted_bytes": truncated.omitted_bytes,
                        "note": format!("Complete stream retained at {object_ref}; use asset.read with {{start, end}} for omitted ranges."),
                    });
                }
                None => {
                    *observed = json!({
                        "object": object_ref,
                        "reference": object_ref,
                        "bytes": length,
                        "range": [0, length],
                        "text": text,
                    });
                }
            },
            Err(_) => {
                observed["text_unavailable"] = json!("Stream is not UTF-8; exact bytes retained")
            }
        }
    }
    // In the shared tree the actor needs the actual command alongside the
    // result (e.g. which relative path produced a diagnostic). Keep one copy.
    if let Some(obj) = run.as_object_mut() {
        obj.remove("intent");
        if obj["host"]["directory_mode"] != "workspace" {
            obj.remove("arguments");
        }
    }
    Ok(())
}

/// Only called by the runner after pending → dispatched. In particular there
/// is no command retry on an error, cancellation or interrupted process.
pub(crate) fn run(
    root: &Path,
    shared_directory: &Path,
    origin: Origin<'_>,
    input: Run,
    mut stop: impl FnMut() -> bool,
) -> Result<Value> {
    let mut workspace = store::Store::open(root)?;
    // At dispatch even a same-decision issue is committed. Resolve names and
    // verify the issuing decision, writing decisions and bytes in one snapshot.
    let db = store::open_inspection(root)?;
    let inputs = input.validated_inputs(&db)?;
    let edition = input.receiving.as_ref().map(|s| crate::neural::issued_files::Edition::open(&db, &s.delivery)).transpose()?;
    let scratch = input
        .directory
        .is_scratch()
        .then(|| {
            tempfile::Builder::new()
                .prefix("personas-project-")
                .tempdir()
        })
        .transpose()?;
    let project = scratch
        .as_ref()
        .map_or(shared_directory, tempfile::TempDir::path);
    let mut files = BTreeMap::new();
    let mut stdin = tempfile::tempfile()?;
    let stdin_source = if let Some(reference) = &input.stdin {
        let (digest, bytes) = content(&db, reference)?;
        stdin.write_all(&bytes)?;
        stdin.rewind()?;
        json!({"reference":reference,"object":format!("object:{digest}"),"bytes":bytes.len()})
    } else if let Some(text) = &input.stdin_text {
        stdin.write_all(text.as_bytes())?;
        stdin.rewind()?;
        Value::Null
    } else {
        Value::Null
    };
    let stdout = tempfile::tempfile()?;
    let stderr = tempfile::tempfile()?;
    let started = now();
    let mut environment = crate::host_command::command_environment();
    let receiver = input.receiving.as_ref().and_then(|_| receiving_launcher());
    // Wire workspace-local tool paths, libraries, and writable install prefixes only for
    // non-receiving `directory: "workspace"` runs. Both `receiving` checks and ordinary
    // `directory: "scratch"` runs stay isolated from mutable shared-workspace tool state.
    if input.receiving.is_none() && input.directory == Directory::Workspace {
        set_env_var_default(
            &mut environment,
            "DEBIAN_FRONTEND",
            OsString::from("noninteractive"),
        );
        set_env_var_default(&mut environment, "PIP_NO_INPUT", OsString::from("1"));
        set_env_var_default(
            &mut environment,
            "PIP_DISABLE_PIP_VERSION_CHECK",
            OsString::from("1"),
        );
        if let Ok(workspace_root) = project.canonicalize() {
            let mut bin_paths = Vec::new();
            let mut seen_bins = BTreeSet::new();
            for &rel in WORKSPACE_BIN_DIRS {
                if let Some(dir) = canonical_workspace_dir(&workspace_root, rel) {
                    if seen_bins.insert(dir.clone()) {
                        bin_paths.push(dir);
                    }
                }
            }
            prepend_env_paths(&mut environment, "PATH", &bin_paths);

            let host_local_writable = host_dir_writable(&environment, ".local");
            if host_local_writable {
                if let Some(home) = host_home_dir(&environment) {
                    let home_local_bin = home.join(".local/bin");
                    if home_local_bin.is_dir() {
                        append_env_path_if_missing(&mut environment, "PATH", &home_local_bin);
                    }
                }
            }

            let has_valid_venv = match canonical_workspace_dir(&workspace_root, ".venv") {
                Some(venv_dir)
                    if venv_dir.join("pyvenv.cfg").is_file() || venv_dir.join("bin").is_dir() =>
                {
                    set_env_var(&mut environment, "VIRTUAL_ENV", venv_dir.into_os_string());
                    environment.retain(|(k, _)| k != "PYTHONHOME");
                    true
                }
                _ => false,
            };

            if !has_valid_venv {
                let python_site_dirs = collect_workspace_python_site_dirs(&workspace_root);
                prepend_env_paths(&mut environment, "PYTHONPATH", &python_site_dirs);
            }

            let lib_paths = collect_workspace_lib_dirs(&workspace_root);
            prepend_env_paths(&mut environment, "LD_LIBRARY_PATH", &lib_paths);
            #[cfg(target_os = "macos")]
            prepend_env_paths(&mut environment, "DYLD_LIBRARY_PATH", &lib_paths);

            if is_dir_writable(&workspace_root) {
                set_env_var_default(
                    &mut environment,
                    "PIP_CACHE_DIR",
                    workspace_root.join(".cache/pip").into_os_string(),
                );
                if !host_local_writable {
                    set_env_var_default(
                        &mut environment,
                        "PYTHONUSERBASE",
                        workspace_root.join(".local").into_os_string(),
                    );
                }
                set_env_var_default_ci(
                    &mut environment,
                    "NPM_CONFIG_CACHE",
                    workspace_root.join(".cache/npm").into_os_string(),
                );
                set_env_var_default_ci(
                    &mut environment,
                    "NPM_CONFIG_PREFIX",
                    workspace_root.join(".local").into_os_string(),
                );
                set_env_var_default(
                    &mut environment,
                    "CARGO_INSTALL_ROOT",
                    workspace_root.join(".local").into_os_string(),
                );
                if !host_dir_writable(&environment, ".cargo") {
                    set_env_var_default(
                        &mut environment,
                        "CARGO_HOME",
                        workspace_root.join(".cache/cargo").into_os_string(),
                    );
                }
                if !host_dir_writable(&environment, ".cache") {
                    set_env_var_default(
                        &mut environment,
                        "XDG_CACHE_HOME",
                        workspace_root.join(".cache").into_os_string(),
                    );
                }
            }
        }
    }
    let mut host = json!({"os":std::env::consts::OS,"arch":std::env::consts::ARCH,
        "effective_uid":unsafe { libc::geteuid() },"working_directory":project,"directory_mode":input.directory,
        "inherited_environment_sha256":crate::host_command::environment_sha256(&environment)});
    let launcher = std::env::var_os("AI_PERSONAS_LOCAL_LAUNCHER").map(PathBuf::from);
    if let Some(path) = &launcher {
        host["launcher"] = json!({"path":path.to_string_lossy()});
    }
    if input.receiving.is_some() {
        host["receiving_environment"] = json!(if receiver.is_some() { "receiving_launcher" } else { "local_toolchain" });
        if let Some(path) = &receiver {
            host["receiving_launcher"] = json!({"path":path.to_string_lossy()});
        }
    }
    let mut cancelled = false;
    let staged = (|| -> Result<()> {
        if !project.is_dir() {
            return Err(failure(format!(
                "Working directory is unavailable: {}",
                project.display()
            )));
        }
        if !inputs.is_empty() {
            let project_root = File::open(project)?;
            for (path, reference) in &inputs {
                if stop() { cancelled = true; return Err(failure("Stopped before staging all inputs")); }
                let (digest, bytes) = if let Some(issue) = &edition {
                    let (source, bytes) = issue.read(reference, None)?;
                    (source.sha256, bytes)
                } else { content(&db, reference)? };
                let state = workspace::stage::input(&project_root, path, &digest, &bytes)
                    .map_err(|e| failure(format!("Cannot stage {path:?}: {e}")))?;
                files.insert(path, json!({"reference":reference,"object":format!("object:{digest}"),"bytes":bytes.len(),"staging":state}));
            }
        }
        Ok(())
    })();
    drop(edition);
    drop(db);
    let mut process_started = false;
    let mut timed_out = false;
    let terminal = (|| -> Result<_> {
        staged?;
        let mut command = launch::prepare(
            &input.program,
            project,
            &environment,
            launcher.as_deref(),
            receiver.as_deref(),
            &mut host,
        )?;
        if stop() {
            cancelled = true;
            return Err(failure("Stopped before launch"));
        }
        let mut child = command
            .env_clear()
            .envs(environment.iter().cloned())
            .args(&input.arguments)
            .current_dir(project)
            .stdin(stdin)
            .stdout(stdout.try_clone()?)
            .stderr(stderr.try_clone()?)
            .process_group(0)
            .spawn()?;
        process_started = true;
        let launched = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return Ok(status),
                outcome => {
                    if outcome.is_ok() {
                        cancelled = stop();
                        timed_out = !cancelled
                            && input
                                .timeout_seconds
                                .is_some_and(|s| launched.elapsed().as_secs() >= s);
                        if !cancelled && !timed_out {
                            std::thread::sleep(Duration::from_millis(80));
                            continue;
                        }
                    }
                    // The child is unreaped; the process group still belongs to this launch.
                    unsafe {
                        libc::kill(-(child.id() as i32), libc::SIGKILL);
                    }
                    let _ = child.kill();
                    let status = child.wait()?;
                    outcome?;
                    return Ok(status);
                }
            }
        }
    })();
    let (exit, signal, error) = match terminal {
        Ok(status) => (
            status.code(),
            status.signal(),
            if timed_out {
                Some(format!(
                    "The selected {} s process deadline elapsed",
                    input.timeout_seconds.unwrap_or_default()
                ))
            } else {
                cancelled.then(|| "Stopped by workspace control".to_owned())
            },
        ),
        Err(error) => (None, None, Some(error.to_string())),
    };
    let stdout = read_stream(stdout)?;
    let stderr = read_stream(stderr)?;
    let mut outputs = BTreeMap::new();
    let mut file_errors = BTreeMap::new();
    if process_started {
        for name in &input.outputs {
            match workspace::read_file(project, name) {
                Ok((_, data)) => {
                    outputs.insert(name, data);
                }
                Err(e) => {
                    file_errors.insert(name, e.to_string());
                }
            }
        }
        for name in &input.outputs_optional {
            if outputs.contains_key(name) || file_errors.contains_key(name) {
                continue;
            }
            match workspace::read_file(project, name) {
                Ok((_, data)) => {
                    outputs.insert(name, data);
                }
                Err(e) => {
                    if e.downcast_ref::<std::io::Error>()
                        .is_none_or(|io| io.kind() != ErrorKind::NotFound)
                    {
                        file_errors.insert(name, e.to_string());
                    }
                }
            }
        }
    }
    let missing: Vec<_> = input
        .outputs
        .iter()
        .filter(|p| !outputs.contains_key(p))
        .collect();
    workspace.transaction(|db| {
        let outputs = outputs.iter().map(|(name, bytes)| Ok((name, store_output_bytes(db, bytes)?)))
            .collect::<Result<BTreeMap<_, _>>>()?;
        let ok = process_started && exit == Some(0) && error.is_none() && !cancelled;
        let id = format!("local-{}", crate::store::sha256_bytes(&serde_json::to_vec(&origin)?));
        let mut body = json!({"format":"local-project-run-v1","engine":"local","origin":"persona","actor":origin.actor,
            "work":origin.work,"invocation":origin.invocation,"operation":origin.operation,"intent":input,
            "argv0":input.program,"arguments":input.arguments,"files_supplied":files,"stdin":stdin_source,"host":host,
            "process_started":process_started,"process_succeeded":ok,"exit_code":exit,"signal":signal,"cancelled":cancelled,"timed_out":timed_out,
            "error":error,"outputs":outputs,"missing_outputs":missing,"file_errors":file_errors,
            "stdout":stream(db,&stdout)?,"stderr":stream(db,&stderr)?,"started":started,"finished":now(),
            "outputs_complete":missing.is_empty(),"success":ok && missing.is_empty()});
        if let Some(text) = &input.stdin_text {
            if input.stdin.is_none() {
                body["stdin_text"] = store_output_bytes(db, text.as_bytes())?;
            }
        }
        if let Some(subject) = &input.receiving {
            body["receiving"] = json!(subject);
        }
        let r = store::write(db, "command_run", &id, 0, &body, origin.invocation)?;
        Ok(json!({"receipt":r.handle(),"result":body}))
    })
}
