//! Publish a complete input file into a shared tree without replacing a peer’s
//! work. The directory descriptors remain anchored while the name is installed.
use super::{mkdir_child, open_relative, StagedFile, WorkspaceEntry};
use crate::neural::{failure, Result};
use sha2::{Digest, Sha256};
use std::{
    io,
    path::{Component, Path},
};

pub(crate) fn input(
    root: &WorkspaceEntry,
    name: &str,
    digest: &str,
    bytes: &[u8],
) -> Result<&'static str> {
    let path = Path::new(name);
    let mut parts = path.components().peekable();
    let mut parent = root.try_clone()?;
    let leaf = loop {
        let Some(Component::Normal(part)) = parts.next() else {
            return Err(failure("Choose a relative project input file"));
        };
        if parts.peek().is_none() {
            break Path::new(part);
        }
        // A concurrent creator may win; open_relative refuses symlinks.
        if let Err(e) = mkdir_child(&parent, part) {
            if e.kind() != io::ErrorKind::AlreadyExists {
                return Err(e.into());
            }
        }
        parent = open_relative(&parent, Path::new(part))?;
        if !parent.metadata()?.is_dir() {
            return Err(failure(format!("Not an input directory: {part:?}")));
        }
    };
    let existing = || -> Result<bool> {
        let mut file = match open_relative(&parent, leaf) {
            Ok(file) => file,
            Err(e)
                if e.downcast_ref::<io::Error>()
                    .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
            {
                return Ok(false)
            }
            Err(e) => return Err(e),
        };
        let meta = file.metadata()?;
        if meta.is_file() && meta.len() == bytes.len() as u64 {
            let mut actual = Sha256::new();
            io::copy(&mut file, &mut actual)?;
            if hex::encode(actual.finalize()) == digest {
                return Ok(true);
            }
        }
        Err(failure(format!("Input {name:?} already exists and is not the selected bytes; choose a new name. Existing entry left untouched.")))
    };
    if existing()? {
        return Ok("present_identical");
    }
    let staged = StagedFile::create(&parent, bytes, None)?;
    match staged.commit(leaf.as_os_str(), false) {
        Ok(()) => {
            parent.sync_all().map_err(|e| {
                failure(format!(
                    "Published {name:?}, but could not sync its directory: {e}"
                ))
            })?;
            Ok("created")
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && existing()? => {
            Ok("present_identical")
        }
        Err(e) => Err(e.into()),
    }
}
