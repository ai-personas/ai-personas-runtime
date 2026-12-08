//! Native host commands. Commands inherit the host account and environment.
//! There is no sandbox, command allowlist, installation gate, or default timeout.
use crate::store::sha256_bytes;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

pub const PROFILE: &str = "host.command.v1";
/// Historical reservation estimate; capture is capped at MAX_CAPTURED_OUTPUT_BYTES.
pub const OUTPUT_ESTIMATE_BYTES: usize = 16 * 1024;
const MAX_CAPTURED_OUTPUT_BYTES: u64 = 32 * 1024 * 1024;
#[cfg(unix)]
pub const SHELL: &str = "/bin/bash";
#[cfg(windows)]
pub const SHELL: &str = "cmd.exe";
#[cfg(not(any(unix, windows)))]
pub const SHELL: &str = "/bin/sh";

fn resolve_shell() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(comspec) = std::env::var_os("ComSpec").filter(|v| !v.is_empty()) {
            let path = PathBuf::from(comspec);
            if path.is_file() {
                return path;
            }
        }
        if let Some(sysroot) = std::env::var_os("SystemRoot")
            .or_else(|| std::env::var_os("WINDIR"))
            .filter(|v| !v.is_empty())
        {
            let candidate = PathBuf::from(sysroot).join("System32").join("cmd.exe");
            if candidate.is_file() {
                return candidate;
            }
        }
        PathBuf::from(SHELL)
    }
    #[cfg(not(windows))]
    {
        PathBuf::from(SHELL)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Inputs {
    /// Shell command or script. Tools and packages may be installed and used directly.
    /// Encode this string once as JSON; backslashes in shell or regex code need JSON escaping.
    pub command: String,
    /// Host working directory. Omission uses the directory shown by the interface.
    #[serde(default)]
    pub working_directory: Option<String>,
    /// Optional command stdin as UTF-8 text or exact materialized byte data.
    /// For a Python script, use command "python3 -" and place its code here as one JSON string.
    /// Do not JSON-encode the script a second time inside this string.
    #[serde(default)]
    pub stdin: Option<Stdin>,
    /// Optional command timeout chosen by the persona. Omission means no timeout.
    #[serde(default)]
    pub timeout_seconds: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Stdin {
    Utf8(String),
    Bytes(Vec<u8>),
}

impl Stdin {
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Utf8(text) => text.as_bytes(),
            Self::Bytes(bytes) => bytes,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputSegment {
    /// Offsets in the observed host log, not in the decoded text.
    pub start_byte: u64,
    pub end_byte: u64,
    pub raw_sha256: String,
    pub text: String,
    /// Invalid UTF-8, including a character cut at a capture boundary, is
    /// replaced in text. The raw range and digest still describe the log bytes.
    pub lossy_utf8: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputCapture {
    /// None means capture was unavailable; it is not an observed empty stream.
    pub bytes_observed: Option<u64>,
    pub capture_complete: bool,
    pub segments: Vec<OutputSegment>,
    /// A live host path, not an immutable retained asset reference.
    pub log_path: Option<String>,
}

impl OutputCapture {
    fn unavailable() -> Self {
        Self {
            bytes_observed: None,
            capture_complete: false,
            segments: Vec::new(),
            log_path: None,
        }
    }

    pub fn retained_text_bytes(&self) -> usize {
        self.segments.iter().map(|segment| segment.text.len()).sum()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Outcome {
    pub succeeded: bool,
    pub process_started: bool,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub timed_out: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_control_observation: Option<serde_json::Value>,
    pub failure: Option<String>,
    pub stdout: OutputCapture,
    pub stderr: OutputCapture,
    pub working_directory: String,
    pub shell: String,
    pub shell_sha256: Option<String>,
    pub runner_artifact_sha256: Option<String>,
    pub effective_uid: u32,
    pub inherited_environment_sha256: String,
    pub elapsed_milliseconds: u64,
}

pub fn revision() -> String {
    sha256_bytes(
        &[
            include_bytes!("host_command.rs").as_slice(),
            include_bytes!("../Cargo.toml").as_slice(),
            include_bytes!("../Cargo.lock").as_slice(),
        ]
        .concat(),
    )
}

fn file_hash(path: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    let mut file = File::open(path).ok()?;
    let mut hash = Sha256::new();
    let mut bytes = [0u8; 65_536];
    loop {
        let count = file.read(&mut bytes).ok()?;
        if count == 0 {
            break;
        }
        hash.update(&bytes[..count]);
    }
    Some(hex::encode(hash.finalize()))
}

fn runner_artifact_hash() -> Option<String> {
    // Every command in this process uses the same executable. Hash it once,
    // rather than rereading a large debug binary before each command launch.
    // Linux's executable handle also preserves the running image's identity
    // when a build replaces the executable at its original filesystem path.
    static HASH: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    HASH.get_or_init(|| {
        #[cfg(target_os = "linux")]
        {
            file_hash(Path::new("/proc/self/exe"))
        }
        #[cfg(not(target_os = "linux"))]
        {
            std::env::current_exe()
                .ok()
                .and_then(|path| file_hash(&path))
        }
    })
    .clone()
}

fn captured(path: &Path, keep_log_path: bool) -> std::io::Result<OutputCapture> {
    let mut file = File::open(path)?;
    let length = file.metadata()?.len();
    let capture_len = length.min(MAX_CAPTURED_OUTPUT_BYTES);
    let capture_complete = length <= MAX_CAPTURED_OUTPUT_BYTES;
    let ranges = if capture_len == 0 {
        Vec::new()
    } else {
        vec![(0, capture_len)]
    };
    let mut segments = Vec::with_capacity(ranges.len());
    for (start, end) in ranges {
        file.seek(SeekFrom::Start(start))?;
        let size = usize::try_from(end - start)
            .map_err(|_| std::io::Error::other("host output length cannot be represented"))?;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(size).map_err(std::io::Error::other)?;
        bytes.resize(size, 0);
        // Bound each read by the observed length (capped at MAX_CAPTURED_OUTPUT_BYTES)
        // even if a background writer appends more output. A shortened file fails capture
        // instead of claiming that an unobserved range was read.
        file.read_exact(&mut bytes)?;
        let text = String::from_utf8_lossy(&bytes);
        let lossy_utf8 = matches!(&text, std::borrow::Cow::Owned(_));
        segments.push(OutputSegment {
            start_byte: start,
            end_byte: end,
            raw_sha256: sha256_bytes(&bytes),
            text: text.into_owned(),
            lossy_utf8,
        });
    }
    Ok(OutputCapture {
        bytes_observed: Some(length),
        capture_complete,
        segments,
        log_path: keep_log_path.then(|| path.to_string_lossy().into_owned()),
    })
}

/// Own the child until its actual exit is observed, including error/unwind paths.
struct RunningCommand {
    child: Child,
    reaped: bool,
}

impl RunningCommand {
    fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        let status = self.child.try_wait()?;
        self.reaped = status.is_some();
        Ok(status)
    }

    fn stop(&mut self) -> std::io::Result<ExitStatus> {
        // The child established its own process group and has not been reaped;
        // its PID cannot have been reused for another process group.
        if !self.reaped {
            crate::platform::kill_process_tree(&mut self.child);
        }
        let status = self.child.wait()?;
        self.reaped = true;
        Ok(status)
    }
}

impl Drop for RunningCommand {
    fn drop(&mut self) {
        if !self.reaped {
            let _ = self.stop();
        }
    }
}

fn is_stripped_env_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    if upper.starts_with("PERSONAS_SIWC_") || upper.starts_with("COLAB_CLI_") {
        return true;
    }
    if matches!(
        upper.as_str(),
        "PERSONAS_OPENAI_API_KEY"
            | "PERSONAS_OPENAI_BINDING"
            | "PERSONAS_OPENROUTER_API_KEY"
            | "PERSONAS_OPENROUTER_BINDING"
            | "PERSONAS_ANTHROPIC_API_KEY"
            | "PERSONAS_ANTHROPIC_BINDING"
            | "PERSONAS_OPENCODE_API_KEY"
            | "PERSONAS_OPENCODE_BINDING"
            | "PERSONAS_LOCAL_LLM_API_KEY"
            | "PERSONAS_LOCAL_LLM_BINDING"
            | "AI_PERSONAS_LOCAL_LLM_URL"
            | "AI_PERSONAS_LOCAL_LLM_MODEL"
            | "AI_PERSONAS_LOCAL_LLM_API_KEY"
            | "PERSONAS_COLAB_CLI_API_KEY"
            | "PERSONAS_COLAB_CLI_BINDING"
            | "AI_PERSONAS_COLAB_URL"
            | "AI_PERSONAS_COLAB_MODEL"
            | "AI_PERSONAS_COLAB_API_KEY"
            | "AI_PERSONAS_COLAB_BIN"
            | "GOOGLE_APPLICATION_CREDENTIALS"
            | "GOOGLE_APPLICATION_CREDENTIALS_JSON"
            | "GOOGLE_CREDENTIALS"
            | "GOOGLE_AUTH_CREDENTIALS"
            | "GOOGLE_IMPERSONATE_SERVICE_ACCOUNT"
            | "GOOGLE_API_CERTIFICATE_CONFIG"
            | "GOOGLE_CLOUD_QUOTA_PROJECT"
            | "GOOGLE_CLOUD_PROJECT"
            | "GCLOUD_PROJECT"
            | "CLOUDSDK_CONFIG"
            | "CLOUDSDK_AUTH_CREDENTIAL_FILE_OVERRIDE"
            | "CLOUDSDK_CONTEXT_AWARE_CERTIFICATE_CONFIG_FILE_PATH"
            | "CLOUDSDK_CORE_ACCOUNT"
            | "PYTHON_KEYRING_BACKEND"
            | "COLAB_CLI_PUBLIC_API"
            | "COLAB_RELEASE_TAG"
            | "OPENAI_API_KEY"
            | "OPENAI_BASE_URL"
            | "OPENROUTER_API_KEY"
            | "ANTHROPIC_API_KEY"
            | "OPENCODE_API_KEY"
            | "GEMINI_API_KEY"
            | "GOOGLE_API_KEY"
            | "HF_TOKEN"
            | "AWS_SECRET_ACCESS_KEY"
            | "AWS_SESSION_TOKEN"
            | "GITHUB_TOKEN"
            | "GH_TOKEN"
            | "SSH_AUTH_SOCK"
            | "LLAMA_API_KEY"
            | "LLAMA_ARG_API_KEY_FILE"
    ) {
        return true;
    }
    upper.ends_with("_API_KEY")
        || upper.ends_with("_SECRET")
        || upper.ends_with("_SECRET_KEY")
        || upper.ends_with("_TOKEN")
        || upper.ends_with("_PASSWORD")
}

/// Snapshot the environment once so the receipt describes the exact command input.
pub(crate) fn command_environment() -> Vec<(OsString, OsString)> {
    let mut environment: Vec<_> = std::env::vars_os()
        .filter(|(name, _)| !is_stripped_env_key(&name.to_string_lossy()))
        .collect();
    environment.sort();
    environment
}

pub(crate) fn environment_sha256(environment: &[(OsString, OsString)]) -> String {
    let mut environment_bytes = Vec::new();
    for (key, value) in environment {
        for part in [key, value] {
            let bytes = crate::platform::os_str_bytes(part.as_os_str());
            environment_bytes.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
            environment_bytes.extend_from_slice(&bytes);
        }
    }
    sha256_bytes(&environment_bytes)
}

/// Run once, after native intent dispatch. The host observes actual work controls
/// before launch and while waiting; this adds no command duration limit.
/// Retain the complete observed output; logs also remain available as host files.
pub fn execute(
    input: &Inputs,
    directory: &Path,
    observe_stop: impl FnMut() -> Option<serde_json::Value>,
) -> Outcome {
    execute_with_start(input, directory, observe_stop, |_, _, _| Ok(()))
}

/// Report the actual launched process and its live log paths. The callback
/// must finish successfully before execution is allowed to continue unobserved.
/// These paths are mutable host files, never immutable output evidence.
pub fn execute_with_start(
    input: &Inputs,
    directory: &Path,
    mut observe_stop: impl FnMut() -> Option<serde_json::Value>,
    mut on_start: impl FnMut(u32, &Path, &Path) -> std::io::Result<()>,
) -> Outcome {
    let started = Instant::now();
    let environment = command_environment();
    let shell_path = resolve_shell();
    let keep_tmp = std::env::var_os("PERSONAS_KEEP_COMMAND_TMP")
        .is_some_and(|value| value == "1");
    let mut outcome = Outcome {
        succeeded: false,
        process_started: false,
        exit_code: None,
        signal: None,
        timed_out: false,
        runtime_control_observation: None,
        failure: None,
        stdout: OutputCapture::unavailable(),
        stderr: OutputCapture::unavailable(),
        working_directory: directory.to_string_lossy().into_owned(),
        shell: shell_path.to_string_lossy().into_owned(),
        shell_sha256: file_hash(&shell_path),
        runner_artifact_sha256: runner_artifact_hash(),
        effective_uid: crate::platform::effective_uid(),
        inherited_environment_sha256: environment_sha256(&environment),
        elapsed_milliseconds: 0,
    };
    let run = (|| -> std::io::Result<()> {
        let launch_dir = crate::platform::canonicalize(directory)?;
        let logs_dir = tempfile::Builder::new()
            .prefix("personas-host-command-")
            .tempdir()?;
        let (logs, _temp_guard) = if keep_tmp {
            (logs_dir.keep(), None)
        } else {
            (logs_dir.path().to_path_buf(), Some(logs_dir))
        };
        let stdout_path = logs.join("stdout.log");
        let stderr_path = logs.join("stderr.log");
        let output = |path: &PathBuf| OpenOptions::new().write(true).create_new(true).open(path);
        let stdout = output(&stdout_path)?;
        let stderr = output(&stderr_path)?;
        if keep_tmp {
            outcome.stdout.log_path = Some(stdout_path.to_string_lossy().into_owned());
            outcome.stderr.log_path = Some(stderr_path.to_string_lossy().into_owned());
        }
        let mut stdin = tempfile::tempfile()?;
        stdin.write_all(input.stdin.as_ref().map(Stdin::as_bytes).unwrap_or(&[]))?;
        stdin.seek(SeekFrom::Start(0))?;
        outcome.runtime_control_observation = observe_stop();
        if outcome.runtime_control_observation.is_some() {
            outcome.failure = Some("runtime control stopped command before process launch".into());
            outcome.stdout = captured(&stdout_path, keep_tmp)?;
            outcome.stderr = captured(&stderr_path, keep_tmp)?;
            return Ok(());
        }
        let mut cmd = Command::new(&shell_path);
        cmd.env_clear()
            .envs(environment.iter().cloned())
            .arg(if cfg!(windows) { "/C" } else { "-c" })
            .arg(&input.command)
            .current_dir(&launch_dir)
            .stdin(Stdio::from(stdin))
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr));
        crate::platform::configure_no_window(&mut cmd);
        crate::platform::configure_process_group(&mut cmd);
        let child = cmd.spawn()?;
        let execution_started = Instant::now();
        let mut child = RunningCommand { child, reaped: false };
        outcome.process_started = true;
        on_start(child.child.id(), &stdout_path, &stderr_path)?;
        let mut next_control_check = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if Instant::now() >= next_control_check {
                outcome.runtime_control_observation = observe_stop();
                if outcome.runtime_control_observation.is_some() {
                    break child.stop()?;
                }
                next_control_check = Instant::now() + Duration::from_millis(250);
            }
            if input
                .timeout_seconds
                .is_some_and(|seconds| execution_started.elapsed() >= Duration::from_secs(seconds))
            {
                outcome.timed_out = true;
                // The timeout is explicitly chosen in this command's input.
                break child.stop()?;
            }
            std::thread::sleep(Duration::from_millis(25));
        };
        outcome.exit_code = status.code();
        outcome.signal = crate::platform::exit_signal(&status);
        outcome.succeeded = status.success() && !outcome.timed_out
            && outcome.runtime_control_observation.is_none();
        outcome.stdout = captured(&stdout_path, keep_tmp)?;
        outcome.stderr = captured(&stderr_path, keep_tmp)?;
        Ok(())
    })();
    if let Err(error) = run {
        outcome.succeeded = false;
        outcome.failure = Some(error.to_string());
    }
    outcome.elapsed_milliseconds = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
    outcome
}
