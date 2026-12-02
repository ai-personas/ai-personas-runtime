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
    ffi::OsString,
    fs::File,
    io::{ErrorKind, Read, Seek, Write},
    os::unix::{
        fs::{OpenOptionsExt, PermissionsExt},
        process::{CommandExt, ExitStatusExt},
    },
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

const DEFAULT_EXCERPT_BYTES: usize = 2048;
pub const MAX_INLINE_STREAM_BYTES: usize = 24_576;

fn utf8_prefix_end(text: &str, max_bytes: usize) -> usize {
    if text.len() <= max_bytes {
        return text.len();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    end
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Run {
    /// Executable name on PATH or path; arguments are literal (not shell syntax).
    pub program: String,
    /// `workspace` runs in the shared project (edits persist); `scratch` (default) stages exact files.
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
    pub stdin: Option<String>,
    /// Inline UTF-8 text for stdin when `stdin` is omitted (e.g. scripts via `python3 -`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdin_text: Option<String>,
    /// Streams to include inline as UTF-8 text (capped; full stream is always retained as an object).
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
                return Err(failure(format!("A receiving check starts in scratch with only the issued files. Conflicting inputs: {}. Omit files, stdin, and stdin_text and use directory:scratch. For additional retained inputs, omit receiving and use an ordinary scratch run, or include the needed files in the issued assembly. Dependencies are not loaded implicitly.", conflicts.join(", "))));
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
        let end = utf8_prefix_end(text, DEFAULT_EXCERPT_BYTES);
        v["excerpt"] = json!(&text[..end]);
        v["excerpt_complete"] = json!(end == bytes.len());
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
            Ok(text) => {
                let end = utf8_prefix_end(&text, MAX_INLINE_STREAM_BYTES);
                if end < length {
                    *observed = json!({
                        "object": object_ref,
                        "reference": object_ref,
                        "bytes": length,
                        "range": [0, end],
                        "text": &text[..end],
                        "truncated": true,
                        "omitted_bytes": length - end,
                        "note": format!("Complete stream retained at {object_ref}; use asset.read with {{start, end}} for later ranges."),
                    });
                } else {
                    *observed = json!({
                        "object": object_ref,
                        "reference": object_ref,
                        "bytes": length,
                        "range": [0, length],
                        "text": text,
                    });
                }
            }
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
    let workspace_bin = (input.directory == Directory::Workspace)
        .then(|| project.join(".bin"))
        .filter(|bin| bin.is_dir());
    if let Some(bin) = &workspace_bin {
        let bin = bin.canonicalize().unwrap_or_else(|_| bin.clone());
        let existing_path = environment
            .iter()
            .find(|(k, _)| k == "PATH")
            .map(|(_, v)| v.clone());
        let joined = match existing_path {
            Some(ref current) if !current.is_empty() => std::env::join_paths(
                std::iter::once(bin.clone()).chain(std::env::split_paths(current)),
            ),
            _ => std::env::join_paths(std::iter::once(bin.clone())),
        };
        if let Ok(new_path) = joined {
            if let Some((_, value)) = environment.iter_mut().find(|(k, _)| k == "PATH") {
                *value = new_path;
            } else {
                environment.push((OsString::from("PATH"), new_path));
                environment.sort();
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
    let receiver = input.receiving.as_ref().and_then(|_| receiving_launcher());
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
        let local_bin_program = workspace_bin
            .as_ref()
            .filter(|_| !input.program.contains('/') && receiver.is_none())
            .filter(|bin| {
                bin.join(&input.program)
                    .metadata()
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            })
            .map(|_| format!(".bin/{}", input.program));
        let launch_program = local_bin_program.as_deref().unwrap_or(&input.program);
        let mut command = launch::prepare(launch_program, project, launcher.as_deref(), receiver.as_deref(), &mut host)?;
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
