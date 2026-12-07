//! Explicit imports preserve actual host bytes, separate from persona authorship.
use super::*;
use std::ffi::OsStr;
use std::path::Component;

pub(super) const INTERFACE: &str = "host-file-import-v1";
const MAX_IMPORT_BYTES: u64 = 64 * 1024 * 1024;

fn validate_relative_components(path: &str, operation_index: usize) -> Result<Vec<&OsStr>> {
    let err = |reason: &str| {
        held(format!(
            "file_import operations[{operation_index}].host_path: {reason}"
        ))
    };
    if path.is_empty() || path.contains('\0') {
        return Err(err("must be a nonempty relative path without NUL bytes"));
    }
    if path.starts_with('/')
        || path.starts_with('\\')
        || path.starts_with("//")
        || path.starts_with("\\\\")
    {
        return Err(err("absolute and UNC paths are not allowed"));
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(err("Windows drive prefixes are not allowed"));
    }
    if path
        .split(['/', '\\'])
        .next()
        .is_some_and(|first| first.contains(':'))
    {
        return Err(err("drive or stream prefixes are not allowed"));
    }
    #[cfg(not(windows))]
    if path.contains('\\') {
        return Err(err("backslashes are not allowed in relative import paths"));
    }
    let requested = Path::new(path);
    if requested.is_absolute() || requested.has_root() {
        return Err(err("absolute paths are not allowed"));
    }
    let mut components = Vec::new();
    for component in requested.components() {
        match component {
            Component::Normal(seg) => components.push(seg),
            _ => {
                return Err(err(
                    "only normal relative path components are allowed (no '.', '..', roots, or prefixes)",
                ));
            }
        }
    }
    if components.is_empty() {
        return Err(err("must contain at least one relative path component"));
    }
    Ok(components)
}

#[cfg(unix)]
fn open_anchored_file(root: &Path, components: &[&OsStr]) -> std::io::Result<fs::File> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;

    let root_canon = crate::platform::canonicalize(root)?;
    let root_c = CString::new(root_canon.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "NUL in root path"))?;
    // SAFETY: root_c is a valid NUL-terminated path; open returns a new owned fd or -1.
    let root_fd = unsafe {
        libc::open(
            root_c.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    };
    if root_fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: root_fd is a fresh owned file descriptor.
    let mut dir = unsafe { fs::File::from_raw_fd(root_fd) };
    let (last, parents) = components
        .split_last()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "empty path"))?;
    for segment in parents {
        let seg_c = CString::new(segment.as_bytes())
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "NUL in path"))?;
        // SAFETY: dir is a live directory fd and seg_c is a single NUL-terminated component.
        let next_fd = unsafe {
            libc::openat(
                dir.as_raw_fd(),
                seg_c.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            )
        };
        if next_fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: next_fd is a fresh owned file descriptor.
        dir = unsafe { fs::File::from_raw_fd(next_fd) };
    }
    let file_c = CString::new(last.as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "NUL in path"))?;
    // Do not follow symlinks or block opening a FIFO before discovering it is not a regular file.
    // SAFETY: dir is a live directory fd and file_c is a single NUL-terminated component.
    let file_fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            file_c.as_ptr(),
            libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK,
        )
    };
    if file_fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: file_fd is a fresh owned file descriptor.
    Ok(unsafe { fs::File::from_raw_fd(file_fd) })
}

#[cfg(not(unix))]
fn open_anchored_file(root: &Path, components: &[&OsStr]) -> std::io::Result<fs::File> {
    let root_canon = crate::platform::canonicalize(root)?;
    let mut current = root_canon.clone();
    for segment in components {
        current.push(segment);
        let meta = fs::symlink_metadata(&current)?;
        if crate::platform::is_reparse_or_symlink(&meta) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "symlinks and reparse points are not allowed",
            ));
        }
    }
    let resolved_canon = crate::platform::canonicalize(&current)?;
    if !resolved_canon.starts_with(&root_canon) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "path escapes working directory",
        ));
    }
    crate::platform::open_nonblocking_read(&resolved_canon)
}

pub(super) fn read(
    prepared: &Prepared,
    operation: &str,
    path: &str,
    expected_sha256: Option<&str>,
    format: p::FileImportFormat,
    operation_index: usize,
) -> Result<(Vec<u8>, RevisionOrigin)> {
    let interface = prepared
        .host_command_interface
        .as_ref()
        .ok_or_else(|| held("file_import requires the ordinary host interface"))?;
    require(
        prepared.request.mode == Mode::Ordinary,
        "file_import requires an ordinary decision",
    )?;
    let control = request_context::decode(prepared)?.control;
    require(
        control["file_import"]["interface"] == INTERFACE,
        "file_import was not offered in this admission",
    )?;
    let components = validate_relative_components(path, operation_index)?;
    let root = Path::new(&interface.default_working_directory);
    let mut resolved = root.to_path_buf();
    for seg in &components {
        resolved.push(seg);
    }
    let file = open_anchored_file(root, &components)
        .map_err(|e| held(format!("file_import operations[{operation_index}].host_path: {e}")))?;
    let meta = file
        .metadata()
        .map_err(|e| held(format!("file_import operations[{operation_index}].host_path: {e}")))?;
    require(
        meta.is_file(),
        &format!("file_import operations[{operation_index}].host_path: requires a regular file"),
    )?;
    require(
        meta.len() <= MAX_IMPORT_BYTES,
        &format!(
            "file_import operations[{operation_index}].host_path: exceeds maximum import size of {} MiB",
            MAX_IMPORT_BYTES / (1024 * 1024)
        ),
    )?;
    let mut bytes = Vec::new();
    file.take(MAX_IMPORT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| held(format!("file_import operations[{operation_index}].host_path: {e}")))?;
    require(
        (bytes.len() as u64) <= MAX_IMPORT_BYTES,
        &format!(
            "file_import operations[{operation_index}].host_path: exceeds maximum import size of {} MiB",
            MAX_IMPORT_BYTES / (1024 * 1024)
        ),
    )?;
    require(
        format == p::FileImportFormat::Bytes || std::str::from_utf8(&bytes).is_ok(),
        &format!("file_import operations[{operation_index}].format: utf8 requires UTF-8 content; bytes were not replaced"),
    )?;
    let sha256 = s::sha256_bytes(&bytes);
    require(
        expected_sha256.is_none_or(|expected| expected == sha256),
        &format!("file_import operations[{operation_index}].expected_sha256: does not match the bytes read; observed_bytes={}; observed_sha256={sha256}. This rejected import retained no native asset. The observation does not establish later host-file contents.", bytes.len()),
    )?;
    let origin = RevisionOrigin::HostFileImport {
        persona: prepared.request.persona.clone(),
        invocation_id: prepared.request.id.clone(),
        operation_id: operation.into(),
        host_path: resolved.to_string_lossy().into_owned(),
        bytes: bytes.len() as u64,
        sha256,
    };
    Ok((bytes, origin))
}
