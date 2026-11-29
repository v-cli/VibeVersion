//! A staged VERSION update: ZIP content is projected without mutating the source.
//! Publish the marker only after the local ZIP and its index have been saved.
use anyhow::{ensure, Context, Result};
use std::fs::{self, File, Permissions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const MAX_VERSION_BYTES: u64 = 64 * 1024;

pub struct VersionUpdate {
    path: PathBuf,
    original: Option<Vec<u8>>,
    permissions: Option<Permissions>,
    content: Vec<u8>,
}

fn read_existing(path: &Path) -> Result<(Option<Vec<u8>>, Option<Permissions>)> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((None, None)),
        Err(e) => return Err(e).context("Cannot inspect VERSION"),
    };
    ensure!(
        metadata.is_file() && !metadata.file_type().is_symlink(),
        "VERSION must be a regular file, not a directory or symbolic link"
    );
    ensure!(
        metadata.len() <= MAX_VERSION_BYTES,
        "VERSION file is too large"
    );
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_VERSION_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_VERSION_BYTES,
        "VERSION file is too large"
    );
    Ok((Some(bytes), Some(metadata.permissions())))
}

impl VersionUpdate {
    pub fn current(project: &Path) -> Result<Option<String>> {
        let (bytes, _) = read_existing(&project.join("VERSION"))?;
        bytes
            .map(String::from_utf8)
            .transpose()
            .context("VERSION must contain UTF-8 text")
    }

    pub fn prepare(project: &Path, id: &str) -> Result<Self> {
        ensure!(
            !id.trim().is_empty() && id.len() <= 200 && !id.chars().any(char::is_control),
            "Version ID must contain 1..200 bytes without control characters"
        );
        let path = project.join("VERSION");
        let (original, permissions) = read_existing(&path)?;
        ensure!(
            permissions.as_ref().is_none_or(|p| !p.readonly()),
            "VERSION is read-only; no version has been saved"
        );
        Ok(Self {
            path,
            original,
            permissions,
            content: format!("{id}\n").into_bytes(),
        })
    }

    /// VERSION is an explicit managed write, even if it is excluded from archive scope.
    pub fn add_to_scope(&self, project: &Path, files: &mut Vec<PathBuf>) {
        let rules = vibe_core::ignore::IgnoreRules::load_from_project(project);
        if !rules.is_ignored(Path::new("VERSION")) && !files.contains(&self.path) {
            files.push(self.path.clone());
            files.sort();
        }
    }

    pub fn content_for(&self, path: &Path) -> Option<&[u8]> {
        (path == self.path).then_some(self.content.as_slice())
    }

    pub fn is_executable(&self) -> bool {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            self.permissions
                .as_ref()
                .is_some_and(|p| p.mode() & 0o111 != 0)
        }
        #[cfg(not(unix))]
        {
            false
        }
    }

    pub fn ensure_unchanged(&self) -> Result<()> {
        let (current, permissions) = read_existing(&self.path)?;
        ensure!(
            current == self.original,
            "VERSION changed during save; refusing to overwrite it"
        );
        ensure!(
            permissions.as_ref().is_none_or(|p| !p.readonly()),
            "VERSION became read-only during save"
        );
        Ok(())
    }

    pub fn publish(&self) -> Result<()> {
        self.ensure_unchanged()?;
        let mut temporary = tempfile::NamedTempFile::new_in(self.path.parent().unwrap())?;
        temporary.write_all(&self.content)?;
        if let Some(permissions) = &self.permissions {
            temporary.as_file().set_permissions(permissions.clone())?;
        }
        temporary.as_file().sync_all()?;
        self.ensure_unchanged()?;
        if self.original.is_none() {
            temporary.persist_noclobber(&self.path)?;
        } else {
            temporary.persist(&self.path)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preparing_a_marker_does_not_modify_the_project() {
        let project = tempfile::tempdir().unwrap();
        let update = VersionUpdate::prepare(project.path(), "new").unwrap();
        assert!(!project.path().join("VERSION").exists());
        update.publish().unwrap();
        assert_eq!(fs::read(project.path().join("VERSION")).unwrap(), b"new\n");
    }

    #[test]
    fn external_marker_edits_are_not_overwritten() {
        let project = tempfile::tempdir().unwrap();
        let path = project.path().join("VERSION");
        fs::write(&path, "old\n").unwrap();
        let update = VersionUpdate::prepare(project.path(), "new").unwrap();
        fs::write(&path, "external edit\n").unwrap();
        assert!(update.publish().is_err());
        assert_eq!(fs::read(path).unwrap(), b"external edit\n");
    }
}
