//! Retires the per-run Kiro agent files written before the shared entry (START-36, SEC-42).

use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest, Sha256};

const NOTE: &str = "workspace-file.json";

#[derive(Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
struct Note {
    workspace: PathBuf,
    relative: PathBuf,
    digest: Vec<u8>,
    bytes: u64,
}

pub(super) fn has_record(run: &Path) -> bool {
    run.join(NOTE).is_file()
}

/// Removes a projection the run still owns, and the folders it leaves empty. User edits and
/// substituted paths are left alone.
pub(super) fn retire(run: &Path) -> io::Result<()> {
    let note_path = run.join(NOTE);
    let data = match fs::read(&note_path) {
        Ok(data) => data,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let note: Note = serde_json::from_slice(&data)?;
    let path = match target(&note.workspace, &note.relative) {
        Ok(path) => path,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::InvalidInput
            ) =>
        {
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    for candidate in [&path.with_extension("json.tmp"), &path] {
        remove_matching(candidate, &note)?;
    }
    let folders = note.relative.components().count() - 1;
    for folder in path.ancestors().skip(1).take(folders) {
        // Another file keeps its folder.
        if fs::remove_dir(folder).is_err() {
            break;
        }
    }
    remove_if_present(&note_path)
}

fn remove_matching(path: &Path, note: &Note) -> io::Result<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if !meta.is_file() || meta.len() != note.bytes {
        return Ok(());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(note.bytes + 1)
        .read_to_end(&mut bytes)?;
    if Sha256::digest(&bytes).as_slice() == note.digest {
        remove_if_present(path)?;
    }
    Ok(())
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// Every config parent must still be inside the same canonical workspace.
fn target(workspace: &Path, relative: &Path) -> io::Result<PathBuf> {
    if workspace.canonicalize()? != workspace {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "workspace path changed",
        ));
    }
    let unsafe_path =
        || io::Error::new(io::ErrorKind::InvalidInput, "unsafe workspace config path");
    let mut path = workspace.to_path_buf();
    let mut parts = relative.components().peekable();
    while let Some(part) = parts.next() {
        let Component::Normal(name) = part else {
            return Err(unsafe_path());
        };
        path.push(name);
        if parts.peek().is_none() {
            return Ok(path);
        }
        if !fs::symlink_metadata(&path)?.is_dir() || path.canonicalize()? != path {
            return Err(unsafe_path());
        }
    }
    Err(unsafe_path())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_retired_legacy_kiro_projection_leaves_the_workspace_as_it_was() {
        let folder = crate::test_folder::TestFolder::new("projection");
        let (run, workspace) = (folder.join("run"), folder.join("workspace"));
        fs::create_dir_all(&run).unwrap();
        fs::create_dir_all(&workspace).unwrap();
        let contents = b"{\"name\":\"facade-0123456789abcdef\"}";
        let note = Note {
            workspace: workspace.canonicalize().unwrap(),
            relative: PathBuf::from(".kiro/agents/facade-0123456789abcdef-0000000000000001.json"),
            digest: Sha256::digest(contents).to_vec(),
            bytes: contents.len() as u64,
        };
        let file = workspace.join(&note.relative);
        let write_legacy_files = || {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, contents).unwrap();
            fs::write(run.join(NOTE), serde_json::to_vec(&note).unwrap()).unwrap();
        };

        write_legacy_files();
        assert!(file.is_file());
        retire(&run).unwrap();
        assert!(!workspace.join(".kiro").exists());
        assert!(workspace.is_dir());

        let own = workspace.join(".kiro/agents/own.json");
        fs::create_dir_all(own.parent().unwrap()).unwrap();
        fs::write(&own, "{}").unwrap();
        write_legacy_files();
        retire(&run).unwrap();
        assert!(own.is_file() && !file.exists());
    }
}
