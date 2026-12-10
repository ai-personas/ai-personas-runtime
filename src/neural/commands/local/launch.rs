//! Preserve the persona's program and literal arguments. A receiving launcher
//! can supply different installed tools; an outer local launcher still applies.
use super::*;

const RECEIVER: &str = "AI_PERSONAS_RECEIVING_LAUNCHER";

pub(in crate::neural) fn receiving_launcher() -> Option<PathBuf> {
    std::env::var_os(RECEIVER).map(PathBuf::from)
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::{
            ffi::CString,
            os::unix::{ffi::OsStrExt, fs::PermissionsExt},
        };
        if meta.permissions().mode() & 0o111 == 0 {
            return false;
        }
        let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        unsafe { libc::access(c_path.as_ptr(), libc::X_OK) == 0 }
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn executable(
    program: &str,
    arguments: &[String],
    cwd: &Path,
    environment: &[(OsString, OsString)],
) -> Result<PathBuf> {
    if program.is_empty() || matches!(program, "." | "..") {
        return Err(failure(format!(
            "Local executable {program:?} was not found or is not executable"
        )));
    }
    if is_path_like(program) {
        let candidate = cwd.join(program);
        for candidate in crate::platform::executable_candidates(
            candidate.parent().unwrap_or(cwd),
            candidate
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(program),
        ) {
            if is_executable_file(&candidate) {
                return Ok(candidate);
            }
        }
        if is_executable_file(&candidate) {
            return Ok(candidate);
        }
        return match std::fs::metadata(&candidate) {
            Ok(meta) if meta.is_dir() => Err(failure(format!(
                "Local program {program:?} names a directory, not an executable file"
            ))),
            Ok(meta) if meta.is_file() => Err(failure(format!(
                "Local file {program:?} exists but is not executable (missing +x permission; run chmod +x or invoke via sh/python3)"
            ))),
            Ok(_) => Err(failure(format!(
                "Local program {program:?} is not a regular executable file"
            ))),
            Err(err) if err.kind() == ErrorKind::NotFound => {
                if candidate.symlink_metadata().is_ok() {
                    Err(failure(format!(
                        "Local executable {program:?} is a broken symlink (target not found)"
                    )))
                } else if program_looks_like_command_line(program, Some(cwd)) {
                    Err(failure(shell_command_program_error(program, arguments)))
                } else {
                    Err(failure(format!(
                        "Local executable {program:?} was not found"
                    )))
                }
            }
            Err(err) => Err(failure(format!(
                "Local executable {program:?} cannot be accessed: {err}"
            ))),
        };
    }
    let mut non_executable_hit: Option<PathBuf> = None;
    if let Some(search_path) = environment
        .iter()
        .find(|(k, _)| {
            k.to_str()
                .is_some_and(|s| s.eq_ignore_ascii_case("PATH"))
        })
        .map(|(_, v)| v.as_os_str())
        .filter(|v| !v.is_empty())
    {
        for dir in std::env::split_paths(search_path) {
            let base = cwd.join(dir);
            for candidate in crate::platform::executable_candidates(&base, program) {
                if is_executable_file(&candidate) {
                    return Ok(candidate);
                }
                if non_executable_hit.is_none()
                    && candidate.metadata().is_ok_and(|meta| meta.is_file())
                {
                    non_executable_hit = Some(candidate);
                }
            }
        }
    }
    if let Some(found) = non_executable_hit {
        return Err(failure(format!(
            "Local executable {program:?} was found at {} but is not executable (missing +x permission)",
            found.display()
        )));
    }
    if program_looks_like_command_line(program, Some(cwd)) {
        return Err(failure(shell_command_program_error(program, arguments)));
    }
    Err(failure(format!(
        "Local executable {program:?} was not found on PATH"
    )))
}

fn digest(file: &mut File) -> Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(file, &mut hash)?;
    Ok(hex::encode(hash.finalize()))
}

fn observe_launcher(path: &Path, setting: &str) -> Result<Value> {
    if !path.is_absolute() {
        return Err(failure(format!("{setting} must name an absolute executable path")));
    }
    let resolved = path.canonicalize()?;
    let mut file = crate::platform::open_nonblocking_read(&resolved)?;
    if !is_executable_file(&resolved) {
        return Err(failure(format!("{setting} does not name an executable file")));
    }
    Ok(json!({"path":path.to_string_lossy(),"resolved":resolved.to_string_lossy(),"sha256_before_launch":digest(&mut file)?}))
}

pub(super) fn prepare(
    program: &str,
    arguments: &[String],
    cwd: &Path,
    environment: &[(OsString, OsString)],
    outer: Option<&Path>,
    receiver: Option<&Path>,
    host: &mut Value,
) -> Result<Command> {
    let target = if let Some(receiver) = receiver {
        let record = observe_launcher(receiver, RECEIVER)?;
        host["resolved_executable"] = record["resolved"].clone();
        host["executable_sha256_before_launch"] = record["sha256_before_launch"].clone();
        host["receiving_launcher"] = record;
        receiver.to_owned()
    } else {
        let target = executable(program, arguments, cwd, environment)?;
        host["resolved_executable"] = json!(target.canonicalize()?);
        if let Ok(mut file) = File::open(&target) {
            host["executable_sha256_before_launch"] = json!(digest(&mut file)?);
        }
        target
    };
    host["executable"] = json!(target);
    let mut cmd = if let Some(outer) = outer {
        host["launcher"] = observe_launcher(outer, "AI_PERSONAS_LOCAL_LAUNCHER")?;
        let mut cmd = Command::new(outer);
        cmd.arg(target);
        cmd
    } else {
        Command::new(target)
    };
    if receiver.is_some() {
        // Resolve inside the selected toolchain, not against the author's PATH.
        cmd.arg(program);
    }
    Ok(cmd)
}
