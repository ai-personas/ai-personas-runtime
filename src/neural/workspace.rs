//! Files selected from the workspace and the runtime's portable computation interface.
pub(crate) mod open;
pub(crate) mod bundle;
pub(crate) mod stage;
use super::{failure, store, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    process::Stdio,
};
#[cfg(unix)]
use std::{
    ffi::CString,
    fs::Permissions,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{ffi::OsStrExt, fs::PermissionsExt},
    },
};

#[cfg(unix)]
pub(crate) type WorkspaceEntry = File;

#[cfg(not(unix))]
pub(crate) enum WorkspaceEntry {
    Dir(PathBuf),
    File(File),
}

#[cfg(not(unix))]
impl WorkspaceEntry {
    pub(crate) fn metadata(&self) -> io::Result<std::fs::Metadata> {
        match self {
            Self::Dir(path) => std::fs::symlink_metadata(path),
            Self::File(file) => file.metadata(),
        }
    }

    pub(crate) fn try_clone(&self) -> io::Result<Self> {
        match self {
            Self::Dir(path) => Ok(Self::Dir(path.clone())),
            Self::File(file) => Ok(Self::File(file.try_clone()?)),
        }
    }

    pub(crate) fn sync_all(&self) -> io::Result<()> {
        match self {
            Self::Dir(_) => Ok(()),
            Self::File(file) => file.sync_all(),
        }
    }

    fn dir_path(&self) -> Result<&Path> {
        match self {
            Self::Dir(path) => Ok(path.as_path()),
            Self::File(_) => Err(failure("Expected a workspace directory")),
        }
    }
}

#[cfg(not(unix))]
impl Read for WorkspaceEntry {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::File(file) => file.read(buf),
            Self::Dir(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot read bytes from a directory",
            )),
        }
    }
}

const MAX_WALK_DEPTH: usize = 64;
const MAX_LIST_ENTRIES: usize = 10_000;
const MAX_SEARCH_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_FIND_EXCERPT_BYTES: usize = 240;

/// Walk from the open workspace directory. A rename or symlink substitution
/// cannot redirect a later path component to an unrelated host file.
pub(super) fn read_file(directory: &Path, name: &str) -> Result<(PathBuf, Vec<u8>)> {
    let (path, mut file) = open_entry(directory, name)?;
    if !file.metadata()?.is_file() {
        return Err(failure(
            "The selected workspace entry is not a regular file",
        ));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok((path, bytes))
}

fn open_entry(directory: &Path, name: &str) -> Result<(PathBuf, WorkspaceEntry)> {
    let path = Path::new(name);
    let relative = if path.is_absolute() {
        path.strip_prefix(directory)?
    } else {
        path
    };
    let root = open_root_dir(directory)?;
    Ok((directory.join(relative), open_relative(&root, relative)?))
}

#[cfg(unix)]
fn open_relative(root: &WorkspaceEntry, relative: &Path) -> Result<WorkspaceEntry> {
    let mut parent = root.try_clone()?;
    let mut components = relative.components().peekable();
    while let Some(part) = components.next() {
        let name = match part {
            Component::Normal(name) => CString::new(name.as_bytes())?,
            Component::CurDir => continue,
            _ => return Err(failure("Select a regular file inside the workspace")),
        };
        let mut flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK;
        if components.peek().is_some() {
            flags |= libc::O_DIRECTORY;
        }
        // openat uses the live parent descriptor. The new File takes sole ownership.
        let next = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags) };
        if next < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        parent = unsafe { File::from_raw_fd(next) };
    }
    Ok(parent)
}

#[cfg(not(unix))]
fn open_relative(root: &WorkspaceEntry, relative: &Path) -> Result<WorkspaceEntry> {
    let mut current = root.dir_path()?.to_path_buf();
    let mut components = relative.components().peekable();
    let mut stepped = false;
    while let Some(part) = components.next() {
        let name = match part {
            Component::Normal(name) => name,
            Component::CurDir => continue,
            _ => return Err(failure("Select a regular file inside the workspace")),
        };
        stepped = true;
        current.push(name);
        let meta = std::fs::symlink_metadata(&current)?;
        if crate::platform::is_reparse_or_symlink(&meta) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "symlinks and reparse points are not followed in workspace",
            )
            .into());
        }
        if components.peek().is_some() && !meta.is_dir() {
            return Err(io::Error::new(io::ErrorKind::NotADirectory, "not a directory").into());
        }
    }
    if !stepped {
        return Ok(WorkspaceEntry::Dir(current));
    }
    let meta = std::fs::symlink_metadata(&current)?;
    if crate::platform::is_reparse_or_symlink(&meta) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "symlinks and reparse points are not followed in workspace",
        )
        .into());
    }
    if meta.is_dir() {
        Ok(WorkspaceEntry::Dir(current))
    } else {
        Ok(WorkspaceEntry::File(File::open(&current)?))
    }
}

pub(crate) fn mkdir_child(parent: &WorkspaceEntry, part: &OsStr) -> io::Result<()> {
    #[cfg(unix)]
    {
        let c = CString::new(part.as_bytes())
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        if unsafe { libc::mkdirat(parent.as_raw_fd(), c.as_ptr(), 0o755) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        match parent {
            WorkspaceEntry::Dir(dir) => std::fs::create_dir(dir.join(part)),
            WorkspaceEntry::File(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "parent is not a directory",
            )),
        }
    }
}

// Enumerate through the open directory rather than resolving its name again.
fn descriptor_path(opened: &WorkspaceEntry) -> PathBuf {
    #[cfg(target_os = "linux")]
    {
        Path::new("/proc/self/fd").join(opened.as_raw_fd().to_string())
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        Path::new("/dev/fd").join(opened.as_raw_fd().to_string())
    }
    #[cfg(not(unix))]
    {
        match opened {
            WorkspaceEntry::Dir(path) => path.clone(),
            WorkspaceEntry::File(_) => PathBuf::new(),
        }
    }
}

fn directory_entries(opened: &WorkspaceEntry) -> std::io::Result<std::fs::ReadDir> {
    std::fs::read_dir(descriptor_path(opened))
}

fn is_hidden_name(name: &OsStr) -> bool {
    #[cfg(unix)]
    {
        name.as_bytes().starts_with(b".")
    }
    #[cfg(not(unix))]
    {
        name.to_str().is_some_and(|s| s.starts_with('.'))
    }
}

fn is_pycache_dir(name: &OsStr, kind: std::fs::FileType) -> bool {
    kind.is_dir() && name == OsStr::new("__pycache__")
}

pub(crate) fn open_root_dir(root: &Path) -> Result<WorkspaceEntry> {
    #[cfg(unix)]
    {
        let dir = File::open(root)?;
        if !dir.metadata()?.is_dir() {
            return Err(failure("Workspace root is not a directory"));
        }
        Ok(dir)
    }
    #[cfg(not(unix))]
    {
        let canon = root.canonicalize()?;
        let meta = std::fs::symlink_metadata(&canon)?;
        if !meta.is_dir() || crate::platform::is_reparse_or_symlink(&meta) {
            return Err(failure("Workspace root is not a directory"));
        }
        Ok(WorkspaceEntry::Dir(canon))
    }
}

fn open_child_dir(parent: &WorkspaceEntry, name: &OsStr) -> Result<Option<WorkspaceEntry>> {
    #[cfg(unix)]
    {
        let c = CString::new(name.as_bytes())?;
        let flags = libc::O_RDONLY
            | libc::O_NOFOLLOW
            | libc::O_CLOEXEC
            | libc::O_NONBLOCK
            | libc::O_DIRECTORY;
        let fd = unsafe { libc::openat(parent.as_raw_fd(), c.as_ptr(), flags) };
        if fd < 0 {
            let err = io::Error::last_os_error();
            if matches!(
                err.raw_os_error(),
                Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP | libc::EACCES)
            ) {
                return Ok(None);
            }
            return Err(err.into());
        }
        Ok(Some(unsafe { File::from_raw_fd(fd) }))
    }
    #[cfg(not(unix))]
    {
        let path = parent.dir_path()?.join(name);
        match std::fs::symlink_metadata(&path) {
            Ok(meta) => {
                if crate::platform::is_reparse_or_symlink(&meta) || !meta.is_dir() {
                    Ok(None)
                } else {
                    Ok(Some(WorkspaceEntry::Dir(path)))
                }
            }
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
                ) =>
            {
                Ok(None)
            }
            Err(err) => Err(err.into()),
        }
    }
}

fn open_child_file(parent: &WorkspaceEntry, name: &OsStr) -> Result<Option<File>> {
    #[cfg(unix)]
    {
        let c = CString::new(name.as_bytes())?;
        let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK;
        let fd = unsafe { libc::openat(parent.as_raw_fd(), c.as_ptr(), flags) };
        if fd < 0 {
            let err = io::Error::last_os_error();
            if matches!(
                err.raw_os_error(),
                Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP | libc::EACCES | libc::EISDIR)
            ) {
                return Ok(None);
            }
            return Err(err.into());
        }
        Ok(Some(unsafe { File::from_raw_fd(fd) }))
    }
    #[cfg(not(unix))]
    {
        let path = parent.dir_path()?.join(name);
        match std::fs::symlink_metadata(&path) {
            Ok(meta) => {
                if crate::platform::is_reparse_or_symlink(&meta) || !meta.is_file() {
                    return Ok(None);
                }
            }
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
                ) =>
            {
                return Ok(None);
            }
            Err(err) => return Err(err.into()),
        }
        match File::open(&path) {
            Ok(file) => Ok(Some(file)),
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
                ) =>
            {
                Ok(None)
            }
            Err(err) => Err(err.into()),
        }
    }
}

fn validate_relative_file_path(path: &str) -> Result<()> {
    if path.is_empty()
        || path.contains(['\0', '\\'])
        || path.split('/').any(|c| matches!(c, "" | "." | ".."))
    {
        return Err(failure(format!(
            "Choose a relative file path inside the workspace: {path:?}"
        )));
    }
    Ok(())
}

fn split_parent_leaf(path: &str) -> Result<(Vec<&str>, &str)> {
    validate_relative_file_path(path)?;
    let mut parts: Vec<&str> = path.split('/').collect();
    let leaf = parts
        .pop()
        .ok_or_else(|| failure("Choose a relative file path inside the workspace"))?;
    Ok((parts, leaf))
}

struct ListEntry {
    name: String,
    kind: &'static str,
    utf8_name: bool,
    bytes: Option<u64>,
}

struct ListCtx {
    max_depth: usize,
    include_hidden: bool,
    entries: Vec<ListEntry>,
    truncated: bool,
}

fn walk_list(
    dir_fd: &WorkspaceEntry,
    prefix: &str,
    prefix_utf8: bool,
    depth: usize,
    ctx: &mut ListCtx,
) -> Result<()> {
    let mut items: Vec<(OsString, std::fs::FileType, Option<u64>)> = Vec::new();
    for entry in directory_entries(dir_fd)? {
        let entry = entry?;
        let name = entry.file_name();
        if !ctx.include_hidden && is_hidden_name(&name) {
            continue;
        }
        let kind = entry.file_type()?;
        if !ctx.include_hidden && is_pycache_dir(&name, kind) {
            continue;
        }
        let bytes = if kind.is_file() {
            match entry.metadata() {
                Ok(meta) => Some(meta.len()),
                Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
                Err(err) => return Err(err.into()),
            }
        } else {
            None
        };
        items.push((name, kind, bytes));
    }
    items.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, kind, bytes) in items {
        if ctx.entries.len() >= MAX_LIST_ENTRIES {
            ctx.truncated = true;
            return Ok(());
        }
        let kind_label = if kind.is_dir() {
            "directory"
        } else if kind.is_file() {
            "file"
        } else if kind.is_symlink() {
            "symlink"
        } else {
            "other"
        };
        let utf8_name = prefix_utf8 && name.to_str().is_some();
        let display = if prefix.is_empty() {
            name.to_string_lossy().into_owned()
        } else {
            format!("{prefix}/{}", name.to_string_lossy())
        };
        ctx.entries.push(ListEntry {
            name: display.clone(),
            kind: kind_label,
            utf8_name,
            bytes,
        });
        if kind.is_dir() && depth < ctx.max_depth {
            if let Some(child) = open_child_dir(dir_fd, &name)? {
                walk_list(&child, &display, utf8_name, depth + 1, ctx)?;
                if ctx.truncated {
                    return Ok(());
                }
            }
        }
    }
    Ok(())
}

pub fn list(
    directory: &Path,
    subpath: &str,
    offset: usize,
    page_size: usize,
    recursive: bool,
    max_depth: Option<usize>,
    include_hidden: bool,
) -> Result<Value> {
    let (selected, opened) = open_entry(directory, subpath)?;
    if !opened.metadata()?.is_dir() {
        return Err(failure("Choose a directory to list"));
    }
    let effective_max = if recursive {
        max_depth.unwrap_or(MAX_WALK_DEPTH).clamp(1, MAX_WALK_DEPTH)
    } else {
        1
    };
    let mut ctx = ListCtx {
        max_depth: effective_max,
        include_hidden,
        entries: Vec::new(),
        truncated: false,
    };
    walk_list(&opened, "", true, 1, &mut ctx)?;
    let count = ctx.entries.len();
    let page: Vec<_> = ctx
        .entries
        .into_iter()
        .skip(offset)
        .take(page_size)
        .map(|entry| {
            let mut item = json!({
                "name": entry.name,
                "kind": entry.kind,
                "utf8_name": entry.utf8_name,
            });
            if let Some(bytes) = entry.bytes {
                item["bytes"] = json!(bytes);
            }
            item
        })
        .collect();
    let mut result = json!({
        "directory": selected.strip_prefix(directory)?,
        "entries": page,
        "total": count,
        "offset": offset,
        "recursive": recursive,
        "include_hidden": include_hidden,
        "contents_supplied": false,
    });
    if let Some(depth) = max_depth {
        result["max_depth"] = json!(depth);
    }
    if ctx.truncated {
        result["truncated"] = json!(true);
    }
    Ok(result)
}

#[cfg(unix)]
fn is_shebang_script(bytes: &[u8]) -> bool {
    let Some(rest) = bytes.strip_prefix(b"#!") else {
        return false;
    };
    let line = rest
        .split(|&b| b == b'\n' || b == b'\r')
        .next()
        .unwrap_or(&[]);
    !line.trim_ascii().is_empty()
}

#[cfg(unix)]
fn file_write_mode(bytes: &[u8], existing_mode: Option<u32>) -> u32 {
    if is_shebang_script(bytes) {
        match existing_mode {
            Some(mode) if mode & 0o111 != 0 => mode,
            // Grant +x only to classes that already have read access (plus owner)
            // so adding a `#!` header never widens a private `0o600` file to `0o755`.
            Some(mode) => mode | ((mode & 0o444) >> 2) | 0o100,
            None => 0o755,
        }
    } else {
        existing_mode.unwrap_or(0o644)
    }
}

/// Write UTF-8 text atomically strictly inside `root` (creating missing parent
/// directories via anchored descriptors, refusing symlinks and path traversal).
pub fn write_file(
    db: &Connection,
    root: &Path,
    path: &str,
    text: &str,
    overwrite: bool,
    expected_sha256: Option<&str>,
) -> Result<Value> {
    let (parents, leaf) = split_parent_leaf(path)?;
    let root_fd = open_root_dir(root)?;
    let (existed, existing_mode) = match open_relative(&root_fd, Path::new(path)) {
        Ok(mut file) => {
            let meta = file.metadata()?;
            if !meta.is_file() {
                return Err(failure(
                    "The selected workspace entry is not a regular file",
                ));
            }
            if !overwrite {
                return Err(failure(format!(
                    "File {path:?} already exists; set overwrite=true to replace it"
                )));
            }
            if let Some(expected) = expected_sha256 {
                let mut current = Vec::new();
                file.read_to_end(&mut current)?;
                let actual = crate::store::sha256_bytes(&current);
                if actual != expected {
                    return Err(failure(format!(
                        "File {path:?} changed on disk (expected sha256 {expected}, found {actual})"
                    )));
                }
            }
            #[cfg(unix)]
            let mode = Some(meta.permissions().mode() & 0o777);
            #[cfg(not(unix))]
            let mode: Option<u32> = None;
            (true, mode)
        }
        Err(err)
            if err
                .downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
        {
            if expected_sha256.is_some() {
                return Err(failure(format!(
                    "File {path:?} does not exist to match expected_sha256"
                )));
            }
            (false, None)
        }
        Err(err) => return Err(err),
    };
    let mut parent = root_fd;
    for part in parents {
        // A concurrent creator may win; open_relative refuses symlinks.
        if let Err(err) = mkdir_child(&parent, OsStr::new(part)) {
            if err.kind() != io::ErrorKind::AlreadyExists {
                return Err(err.into());
            }
        }
        parent = open_relative(&parent, Path::new(part))?;
        if !parent.metadata()?.is_dir() {
            return Err(failure(format!("Not a directory: {part:?}")));
        }
    }
    let bytes = text.as_bytes();
    let dir = descriptor_path(&parent);
    let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
    #[cfg(unix)]
    {
        let mode = file_write_mode(bytes, existing_mode);
        temp.as_file()
            .set_permissions(Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    let _ = existing_mode;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    if existed {
        temp.persist(dir.join(leaf)).map_err(|e| e.error)?;
    } else {
        temp.persist_noclobber(dir.join(leaf))
            .map_err(|e| e.error)?;
    }
    parent.sync_all()?;
    let digest = store::put_bytes(db, "text/plain; charset=utf-8", bytes)?;
    Ok(json!({
        "path": path,
        "bytes": bytes.len(),
        "sha256": digest,
        "object": format!("object:{digest}"),
        "created_or_updated": if existed { "updated" } else { "created" },
    }))
}

/// Replace exact UTF-8 text atomically strictly inside `root` (no symlink or
/// traversal escape). Fails if `old_text` is empty, missing, or ambiguous when
/// `replace_all` is false.
pub fn edit_file(
    db: &Connection,
    root: &Path,
    path: &str,
    old_text: &str,
    new_text: &str,
    replace_all: bool,
) -> Result<Value> {
    if old_text.is_empty() {
        return Err(failure("old_text must be non-empty"));
    }
    let (parents, leaf) = split_parent_leaf(path)?;
    let mut parent = open_root_dir(root)?;
    for part in parents {
        parent = open_relative(&parent, Path::new(part))?;
        if !parent.metadata()?.is_dir() {
            return Err(failure(format!("Not a directory: {part:?}")));
        }
    }
    let mut file = open_relative(&parent, Path::new(leaf))?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(failure(
            "The selected workspace entry is not a regular file",
        ));
    }
    #[cfg(unix)]
    let existing_mode = meta.permissions().mode() & 0o777;
    let mut raw = Vec::new();
    file.read_to_end(&mut raw)?;
    // Drop the open read handle before replacing the file (required on Windows).
    drop(file);
    let content =
        String::from_utf8(raw).map_err(|_| failure(format!("File {path:?} is not valid UTF-8")))?;
    let count = content.matches(old_text).count();
    if count == 0 {
        return Err(failure(format!("old_text not found in {path:?}")));
    }
    if !replace_all && count > 1 {
        return Err(failure(format!(
            "old_text matched {count} times in {path:?}; provide more surrounding context or set replace_all=true"
        )));
    }
    let (updated, replacements) = if replace_all {
        (content.replace(old_text, new_text), count)
    } else {
        (content.replacen(old_text, new_text, 1), 1)
    };
    let bytes = updated.as_bytes();
    let dir = descriptor_path(&parent);
    let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
    #[cfg(unix)]
    {
        let mode = file_write_mode(bytes, Some(existing_mode));
        temp.as_file()
            .set_permissions(Permissions::from_mode(mode))?;
    }
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(dir.join(leaf)).map_err(|e| e.error)?;
    parent.sync_all()?;
    let digest = store::put_bytes(db, "text/plain; charset=utf-8", bytes)?;
    Ok(json!({
        "path": path,
        "replacements": replacements,
        "bytes": bytes.len(),
        "sha256": digest,
        "object": format!("object:{digest}"),
    }))
}

fn utf8_floor_boundary(s: &str, max_index: usize) -> usize {
    let mut i = max_index.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn utf8_ceil_boundary(s: &str, min_index: usize) -> usize {
    let mut i = min_index.min(s.len());
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

fn line_excerpt(line: &str, match_start: usize, max_bytes: usize) -> String {
    if line.len() <= max_bytes {
        return line.to_owned();
    }
    let half = max_bytes / 2;
    let raw_start = match_start.saturating_sub(half);
    let raw_end = raw_start.saturating_add(max_bytes).min(line.len());
    let raw_start = if raw_end == line.len() {
        line.len().saturating_sub(max_bytes)
    } else {
        raw_start
    };
    let start = utf8_ceil_boundary(line, raw_start);
    let end = utf8_floor_boundary(line, raw_end).max(start);
    let mut excerpt = String::new();
    if start > 0 {
        excerpt.push_str("...");
    }
    excerpt.push_str(&line[start..end]);
    if end < line.len() {
        excerpt.push_str("...");
    }
    excerpt
}

struct FindCtx<'a> {
    query: &'a str,
    compiled: Option<&'a regex::Regex>,
    include_hidden: bool,
    limit: usize,
    matches: Vec<Value>,
    truncated: bool,
    files_searched: usize,
}

fn search_open_file(file: File, rel_path: &str, ctx: &mut FindCtx<'_>) -> Result<()> {
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > MAX_SEARCH_FILE_BYTES {
        return Ok(());
    }
    let mut buf = Vec::new();
    file.take(MAX_SEARCH_FILE_BYTES + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_SEARCH_FILE_BYTES || buf.contains(&0) {
        return Ok(());
    }
    let Ok(text) = std::str::from_utf8(&buf) else {
        return Ok(());
    };
    ctx.files_searched += 1;
    for (idx, line) in text.lines().enumerate() {
        let found = match ctx.compiled {
            Some(re) => re.find(line).map(|m| m.start()),
            None => line.find(ctx.query),
        };
        if let Some(match_start) = found {
            if ctx.matches.len() >= ctx.limit {
                ctx.truncated = true;
                return Ok(());
            }
            ctx.matches.push(json!({
                "path": rel_path,
                "line": idx + 1,
                "excerpt": line_excerpt(line, match_start, MAX_FIND_EXCERPT_BYTES),
            }));
        }
    }
    Ok(())
}

fn walk_find(
    dir_fd: &WorkspaceEntry,
    prefix: &str,
    depth: usize,
    ctx: &mut FindCtx<'_>,
) -> Result<()> {
    let mut items: Vec<(OsString, std::fs::FileType)> = Vec::new();
    for entry in directory_entries(dir_fd)? {
        let entry = entry?;
        let name = entry.file_name();
        if !ctx.include_hidden && is_hidden_name(&name) {
            continue;
        }
        let kind = entry.file_type()?;
        if kind.is_symlink() || (!ctx.include_hidden && is_pycache_dir(&name, kind)) {
            continue;
        }
        items.push((name, kind));
    }
    items.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, kind) in items {
        if ctx.truncated {
            return Ok(());
        }
        let rel = if prefix.is_empty() {
            name.to_string_lossy().into_owned()
        } else {
            format!("{prefix}/{}", name.to_string_lossy())
        };
        if kind.is_dir() {
            if depth < MAX_WALK_DEPTH {
                if let Some(child) = open_child_dir(dir_fd, &name)? {
                    walk_find(&child, &rel, depth + 1, ctx)?;
                }
            }
        } else if kind.is_file() {
            if let Some(file) = open_child_file(dir_fd, &name)? {
                search_open_file(file, &rel, ctx)?;
            }
        }
    }
    Ok(())
}

/// Walk `root` (or `path_prefix` inside `root`) skipping symlinks, hidden
/// entries by default, binary files, and files > 2 MiB. Returns bounded line
/// matches capped at `max_matches.clamp(1, 100)`.
pub fn find_text(
    root: &Path,
    query: &str,
    regex: bool,
    path_prefix: Option<&str>,
    include_hidden: bool,
    max_matches: usize,
) -> Result<Value> {
    if query.is_empty() {
        return Err(failure("Provide a non-empty search query"));
    }
    let compiled = regex
        .then(|| regex::RegexBuilder::new(query).size_limit(1 << 20).build())
        .transpose()
        .map_err(|e| failure(format!("Invalid regular expression: {e}")))?;
    let limit = max_matches.clamp(1, 100);
    let root_fd = open_root_dir(root)?;
    let prefix_clean = match path_prefix {
        None | Some("") | Some(".") => String::new(),
        Some(raw) => {
            if raw.contains(['\0', '\\']) || Path::new(raw).is_absolute() {
                return Err(failure(format!(
                    "Choose a relative path_prefix inside the workspace: {raw:?}"
                )));
            }
            let mut parts = Vec::new();
            for component in Path::new(raw).components() {
                match component {
                    Component::Normal(part) => {
                        let part = part.to_str().ok_or_else(|| {
                            failure("path_prefix must be valid UTF-8")
                        })?;
                        parts.push(part);
                    }
                    Component::CurDir => {}
                    _ => {
                        return Err(failure(format!(
                            "Choose a relative path_prefix inside the workspace: {raw:?}"
                        )));
                    }
                }
            }
            parts.join("/")
        }
    };
    let start_fd = if prefix_clean.is_empty() {
        root_fd
    } else {
        open_relative(&root_fd, Path::new(&prefix_clean))?
    };
    let start_meta = start_fd.metadata()?;
    let mut ctx = FindCtx {
        query,
        compiled: compiled.as_ref(),
        include_hidden,
        limit,
        matches: Vec::new(),
        truncated: false,
        files_searched: 0,
    };
    if start_meta.is_file() {
        #[cfg(unix)]
        let file = start_fd;
        #[cfg(not(unix))]
        let file = match start_fd {
            WorkspaceEntry::File(file) => file,
            WorkspaceEntry::Dir(_) => unreachable!(),
        };
        search_open_file(file, &prefix_clean, &mut ctx)?;
    } else if start_meta.is_dir() {
        walk_find(&start_fd, &prefix_clean, 0, &mut ctx)?;
    } else {
        return Err(failure(
            "path_prefix must name a directory or regular file inside the workspace",
        ));
    }
    Ok(json!({
        "query": query,
        "regex": regex,
        "path_prefix": if prefix_clean.is_empty() { Value::Null } else { json!(prefix_clean) },
        "include_hidden": include_hidden,
        "max_matches": limit,
        "matches": ctx.matches,
        "match_count": ctx.matches.len(),
        "truncated": ctx.truncated,
        "files_searched": ctx.files_searched,
    }))
}

pub(super) struct Program {
    pub source: String,
    pub bytes: Vec<u8>,
}
impl Program {
    pub fn format(&self) -> &'static str {
        if self.bytes.starts_with(b"\0asm") {
            "wasm"
        } else {
            "wat"
        }
    }
}

pub(super) fn program(db: &Connection, reference: &str) -> Result<Program> {
    let record = store::exact(db, reference)?;
    if record.reference.kind != "asset" {
        return Err(failure(
            "compute.run requires an exact program asset revision",
        ));
    }
    let digest = record.body["blob"]
        .as_str()
        .ok_or_else(|| failure("Program bytes unavailable"))?;
    let bytes = store::bytes(db, digest)?;
    if !bytes.starts_with(b"\0asm") {
        std::str::from_utf8(&bytes)
            .map_err(|_| failure("Use a WebAssembly binary module or UTF-8 WebAssembly text"))?;
    }
    Ok(Program {
        source: format!("object:{digest}"),
        bytes,
    })
}

#[derive(Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum WorkerProgram {
    Text(String),
    Binary { wasm_base64: String },
}

/// The worker runs only the retained module through the import-free compute ABI.
/// Its process lifetime allows pause and cancel to interrupt a long calculation.
pub(super) async fn compute(
    program: Program,
    input: String,
    stopped: impl Fn() -> bool,
) -> Result<crate::computation::Outcome> {
    use tokio::io::AsyncWriteExt;
    // An application update can unlink the running binary while its decisions
    // are still in flight. Linux can execute the same open image directly.
    #[cfg(target_os = "linux")]
    let executable = std::path::PathBuf::from("/proc/self/exe");
    #[cfg(not(target_os = "linux"))]
    let executable = std::env::current_exe()?;
    let mut command = tokio::process::Command::new(executable);
    command.env_clear().env("LC_ALL", "C");
    if let Some(path) = std::env::var_os("PATH") {
        command.env("PATH", path);
    }
    let mut child = command
        .arg("compute-worker")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| failure("Worker input unavailable"))?;
    let module = if program.format() == "wasm" {
        WorkerProgram::Binary {
            wasm_base64: STANDARD.encode(program.bytes),
        }
    } else {
        WorkerProgram::Text(String::from_utf8(program.bytes)?)
    };
    let payload = serde_json::to_vec(&(module, input))?;
    let completed = async move {
        stdin.write_all(&payload).await?;
        drop(stdin);
        let output = child.wait_with_output().await?;
        if !output.status.success() {
            return Err(failure(format!(
                "Computation worker exited with {}",
                output.status
            )));
        }
        Ok(serde_json::from_slice(&output.stdout)?)
    };
    tokio::pin!(completed);
    loop {
        tokio::select! {
            result = &mut completed => return result,
            _ = tokio::time::sleep(std::time::Duration::from_millis(100)) => {
                if stopped() { return Err(failure("Computation interrupted by workspace control")); }
            }
        }
    }
}

pub fn compute_worker() -> Result<()> {
    let (module, input): (WorkerProgram, String) =
        serde_json::from_reader(std::io::stdin().lock())?;
    let bytes = match module {
        WorkerProgram::Text(text) => text.into_bytes(),
        WorkerProgram::Binary { wasm_base64 } => STANDARD.decode(wasm_base64)?,
    };
    serde_json::to_writer(
        std::io::stdout().lock(),
        &crate::computation::execute_bytes(&bytes, &input),
    )?;
    Ok(())
}

pub(super) fn byte_digest(db: &Connection, reference: &str) -> Result<String> {
    if let Some(digest) = reference.strip_prefix("object:") {
        let known: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM objects WHERE digest=?1)",
            [digest],
            |r| r.get(0),
        )?;
        if known {
            return Ok(digest.to_owned());
        }
        return Err(failure("Unknown byte object"));
    }
    let record = store::exact(db, reference)?;
    if record.reference.kind != "asset" || record.reference.handle() != reference {
        return Err(failure("Use an exact asset revision or byte object"));
    }
    record.body["blob"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| failure("Asset has no content"))
}

pub(super) async fn controlled<T>(
    future: impl std::future::Future<Output = Result<T>>,
    stopped: &mut impl FnMut() -> bool,
) -> Result<T> {
    tokio::pin!(future);
    loop {
        if stopped() {
            return Err(failure(
                "Operation interrupted by workspace control",
            ));
        }
        tokio::select! {
            result = &mut future => return result,
            _ = tokio::time::sleep(std::time::Duration::from_millis(100)) => {}
        }
    }
}

pub(super) fn node_executable() -> Result<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .filter(|p| p.is_absolute())
        .flat_map(|p| crate::platform::executable_candidates(&p, "node"))
        .find(|p| crate::platform::is_executable_file(p))
        .ok_or_else(|| failure("A Node.js host with --permission is required on PATH"))?
        .canonicalize()
        .map_err(Into::into)
}
