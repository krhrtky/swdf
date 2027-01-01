use crate::{
    contract::{hash, parse},
    local::profile::digest,
};
use anyhow::{Context, Result, ensure};
use rustix::fs::{FlockOperation, Mode, OFlags, flock, open};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    env,
    fs::{self, File},
    io::{ErrorKind, Read, Seek, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
};

const IN_USE: &str = "GITHUB_REPOSITORY_IN_USE";
const INVALID: &str = "INVALID_INSTANCE_REGISTRY";
const NOT_OWNER: &str = "GITHUB_INSTANCE_MISMATCH";

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Owner {
    dir: PathBuf,
    authority: String,
    expires: u64,
}

pub(super) struct Registry {
    file: File,
    key: String,
}

fn directory(dir: &Path) -> Result<PathBuf> {
    let path = dir.canonicalize()?;
    ensure!(path.is_dir(), "INVALID_INSTANCE_DIRECTORY");
    Ok(path)
}

impl Registry {
    pub fn lock(node_id: &str) -> Result<Self> {
        let home = env::var_os("HOME").context("HOME")?;
        Self::lock_at(Path::new(&home), node_id)
    }

    pub(super) fn lock_at(home: &Path, node_id: &str) -> Result<Self> {
        ensure!(home.is_absolute() && !node_id.is_empty(), INVALID);
        let mut root = directory(home)?;
        for name in [".local", "state", "swdf", "instances"] {
            root.push(name);
            if let Err(error) = fs::DirBuilder::new().mode(0o700).create(&root) {
                ensure!(error.kind() == ErrorKind::AlreadyExists, "{error}");
            }
            ensure!(root.symlink_metadata()?.is_dir(), INVALID);
        }
        let key = digest(node_id.as_bytes());
        let path = root.join(format!("{key}.json"));
        let flags = OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
        let mode = Mode::RUSR | Mode::WUSR;
        let (fd, new) = match open(&path, flags | OFlags::CREATE | OFlags::EXCL, mode) {
            Ok(fd) => (fd, true),
            Err(rustix::io::Errno::EXIST) => (open(&path, flags, mode)?, false),
            Err(error) => return Err(error.into()),
        };
        let file = File::from(fd);
        flock(&file, FlockOperation::LockExclusive)?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && meta.nlink() == 1 && meta.mode() & 0o077 == 0,
            INVALID
        );
        let registry = Self { file, key };
        if new {
            registry.write(None)?;
            File::open(root)?.sync_all()?;
        } else {
            let _ = registry.read()?;
        }
        Ok(registry)
    }

    fn read(&self) -> Result<Option<Owner>> {
        let mut file = &self.file;
        file.rewind()?;
        let mut bytes = Vec::new();
        file.take(65_537).read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= 65_536, INVALID);
        let (owner, checksum): (Value, String) =
            serde_json::from_value(parse(&bytes).context(INVALID)?).context(INVALID)?;
        ensure!(checksum == hash(&json!([self.key, owner])), INVALID);
        serde_json::from_value(owner).context(INVALID)
    }

    fn write(&self, registration: Option<&Owner>) -> Result<()> {
        // 削除や置換をすると、ロック中でも別のプロセスが新しい inode を確保できる。
        let owner = serde_json::to_value(registration)?;
        let checksum = hash(&json!([self.key, owner]));
        let bytes = serde_json::to_vec(&(owner, checksum))?;
        let mut file = &self.file;
        file.rewind()?;
        file.write_all(&bytes)?;
        file.set_len(bytes.len() as u64)?;
        file.sync_all()?;
        Ok(())
    }

    pub fn available(&self, now: u64) -> Result<()> {
        ensure!(now > 0, "CLOCK");
        if let Some(owner) = self.read()? {
            ensure!(now >= owner.expires, IN_USE);
        }
        Ok(())
    }

    pub fn register(&self, dir: &Path, authority: &str, issued: u64, expires: u64) -> Result<()> {
        ensure!(issued > 0 && expires > issued, "DELEGATION_EXPIRED");
        ensure!(expires < (1 << 53), "INVALID_EXPIRY");
        ensure!(
            authority.len() == 64 && authority.bytes().all(|b| b.is_ascii_hexdigit()),
            "INVALID_AUTHORITY"
        );
        let next = Owner {
            dir: directory(dir)?,
            authority: authority.into(),
            expires,
        };
        if let Some(owner) = self.read()? {
            if owner == next {
                return Ok(());
            }
            ensure!(issued >= owner.expires, IN_USE);
        }
        self.write(Some(&next))
    }

    pub fn verify(&self, dir: &Path, authority: &str) -> Result<()> {
        let owner = self.read()?.context(NOT_OWNER)?;
        ensure!(owner.dir == directory(dir)?, IN_USE);
        ensure!(owner.authority == authority, NOT_OWNER);
        Ok(())
    }

    pub fn release(&self, dir: &Path, authority: &str) -> Result<()> {
        if self.read()?.is_none() {
            return Ok(());
        }
        self.verify(dir, authority)?;
        self.write(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use tempfile::tempdir;

    #[test]
    fn restarting_requires_the_registered_directory_and_delegation() -> Result<()> {
        let home = tempdir()?;
        let first = tempdir()?;
        let second = tempdir()?;
        let authority = digest(b"first");
        let other = digest(b"second");
        let registry = Registry::lock_at(home.path(), "repo")?;
        registry.available(10)?;
        registry.register(first.path(), &authority, 10, 20)?;
        drop(registry);

        let registry = Registry::lock_at(home.path(), "repo")?;
        let alias = home.path().join("alias");
        symlink(first.path(), &alias)?;
        registry.verify(&alias, &authority)?;
        assert!(registry.available(11).is_err());
        registry.register(&alias, &authority, 10, 20)?;
        assert_eq!(registry.available(19).unwrap_err().to_string(), IN_USE);
        assert!(registry.register(first.path(), &other, 11, 30).is_err());
        assert!(registry.release(first.path(), &other).is_err());
        assert!(registry.release(second.path(), &authority).is_err());
        registry.verify(first.path(), &authority)?;
        registry.release(first.path(), &authority)?;
        registry.release(first.path(), &authority)?;
        assert!(registry.verify(first.path(), &authority).is_err());
        registry.available(19)?;
        registry.register(second.path(), &other, 19, 30)?;
        registry.verify(second.path(), &other)
    }

    #[test]
    fn expiry_allows_takeover_and_a_late_stop_cannot_release_the_new_owner() -> Result<()> {
        let home = tempdir()?;
        let first = tempdir()?;
        let second = tempdir()?;
        let old = digest(b"old");
        let new = digest(b"new");
        let registry = Registry::lock_at(home.path(), "repo")?;
        registry.available(10)?;
        registry.register(first.path(), &old, 10, 20)?;
        let independent = Registry::lock_at(home.path(), "other")?;
        independent.available(11)?;
        independent.register(second.path(), &new, 11, 50)?;
        registry.available(20)?;
        registry.register(second.path(), &new, 20, 30)?;
        assert!(registry.release(first.path(), &old).is_err());
        assert!(registry.verify(first.path(), &old).is_err());
        registry.verify(second.path(), &new)?;
        independent.verify(second.path(), &new)
    }

    #[test]
    fn the_lock_survives_updates_and_corruption_does_not_clear_a_claim() -> Result<()> {
        let home = tempdir()?;
        let dir = tempdir()?;
        let registry = Registry::lock_at(home.path(), "../repo")?;
        registry.available(10)?;
        registry.register(dir.path(), &digest(b"grant"), 10, 20)?;
        let path = home
            .path()
            .join(".local/state/swdf/instances")
            .join(format!("{}.json", digest(b"../repo")));
        let contender = File::options().read(true).write(true).open(&path)?;
        assert!(flock(&contender, FlockOperation::NonBlockingLockExclusive).is_err());
        drop(registry);
        flock(&contender, FlockOperation::NonBlockingLockExclusive)?;
        drop(contender);

        let mut damaged: Value = serde_json::from_slice(&fs::read(&path)?)?;
        damaged[0]["expires"] = json!(1);
        let bytes = serde_json::to_vec(&damaged)?;
        fs::write(&path, &bytes)?;
        assert!(Registry::lock_at(home.path(), "../repo").is_err());
        assert_eq!(fs::read(path)?, bytes);
        Ok(())
    }

    #[test]
    fn a_link_cannot_redirect_the_registry_to_an_existing_file() -> Result<()> {
        let home = tempdir()?;
        let root = home.path().join(".local/state/swdf/instances");
        fs::create_dir_all(&root)?;
        let original = home.path().join("keep");
        fs::write(&original, b"untouched")?;
        symlink(&original, root.join(format!("{}.json", digest(b"repo"))))?;
        assert!(Registry::lock_at(home.path(), "repo").is_err());
        assert_eq!(fs::read(original)?, b"untouched");
        Ok(())
    }
}
