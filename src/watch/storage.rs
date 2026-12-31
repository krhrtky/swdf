use super::wire::valid_id;
use anyhow::{Context, Result, ensure};
use rustix::{
    fd::OwnedFd,
    fs::{self, AtFlags, FileType, Mode, OFlags, Stat},
    process::geteuid,
};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::File,
    io::ErrorKind,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

fn directory(fd: &OwnedFd, private: bool) -> Result<()> {
    let s = fs::fstat(fd)?;
    ensure!(
        s.st_uid == geteuid().as_raw() && FileType::from_raw_mode(s.st_mode) == FileType::Directory
    );
    ensure!(s.st_mode & 0o022 == 0 && (!private || s.st_mode & 0o7777 == 0o700));
    Ok(())
}

fn regular(s: &Stat) -> Result<()> {
    ensure!(
        s.st_uid == geteuid().as_raw()
            && FileType::from_raw_mode(s.st_mode) == FileType::RegularFile
    );
    ensure!(s.st_nlink == 1 && s.st_mode & 0o7777 == 0o600);
    Ok(())
}

pub struct Scope(OwnedFd);

fn resolve_workdir(mut path: &Path) -> Result<PathBuf> {
    let mut missing = Vec::new();
    while let Err(error) = path.symlink_metadata() {
        if error.kind() != ErrorKind::NotFound {
            return Err(error.into());
        }
        missing.push(path.file_name().context("DIR")?);
        path = path.parent().context("DIR")?;
    }
    let mut resolved = path.canonicalize()?;
    resolved.extend(missing.into_iter().rev());
    Ok(resolved)
}

impl Scope {
    pub fn open(create: bool, workdirs: &[PathBuf]) -> Result<Self> {
        let home = PathBuf::from(env::var_os("HOME").context("HOME")?);
        let cwd = env::current_dir()?.canonicalize()?;
        Self::open_at(&home, &cwd, create, workdirs)
    }
    #[cfg(test)]
    pub(super) fn at(home: &Path, cwd: &Path, create: bool) -> Result<Self> {
        Self::open_at(home, cwd, create, &[])
    }
    pub(super) fn open_at(
        home: &Path,
        cwd: &Path,
        create: bool,
        workdirs: &[PathBuf],
    ) -> Result<Self> {
        let home: PathBuf = home.components().collect();
        ensure!(home.is_absolute() && home.symlink_metadata()?.is_dir());
        let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::DIRECTORY | OFlags::NOFOLLOW;
        let mut dir = fs::open(&home, flags, Mode::empty())?;
        directory(&dir, false)?;
        #[cfg(target_os = "macos")]
        let case_sensitive = {
            use std::os::fd::AsRawFd;
            unsafe { libc::fpathconf(dir.as_raw_fd(), libc::_PC_CASE_SENSITIVE) > 0 }
        };
        #[cfg(not(target_os = "macos"))]
        let case_sensitive = true;
        let comparable = |path: PathBuf| {
            if case_sensitive {
                path
            } else {
                PathBuf::from(path.as_os_str().to_ascii_lowercase())
            }
        };
        let hash = format!("{:x}", Sha256::digest(cwd.as_os_str().as_bytes()));
        let destination = comparable(
            home.canonicalize()?
                .join(".local/state/swdf/watch")
                .join(&hash),
        );
        ensure!(!destination.starts_with(comparable(cwd.to_path_buf())));
        for dir in workdirs {
            let work = comparable(resolve_workdir(&cwd.join(dir))?);
            ensure!(!destination.starts_with(&work) && !work.starts_with(&destination));
        }
        for (index, part) in [".local", "state", "swdf", "watch", &hash]
            .into_iter()
            .enumerate()
        {
            if create {
                match fs::mkdirat(&dir, part, Mode::RWXU) {
                    Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                    Err(e) => return Err(e.into()),
                }
            }
            dir = fs::openat(&dir, part, flags, Mode::empty())?;
            directory(&dir, index >= 3)?;
        }
        Ok(Self(dir))
    }
    pub fn ids(&self) -> Result<Vec<String>> {
        let mut ids = Vec::new();
        for entry in fs::Dir::read_from(&self.0)? {
            let entry = entry?;
            let Ok(name) = entry.file_name().to_str() else {
                continue;
            };
            if let Some(id) = name.strip_suffix(".jsonl").filter(|s| valid_id(s)) {
                ids.push(id.to_owned());
            }
        }
        Ok(ids)
    }
    pub fn create(&self, id: &str) -> Result<File> {
        ensure!(valid_id(id));
        let fd = fs::openat(
            &self.0,
            format!("{id}.jsonl"),
            OFlags::WRONLY
                | OFlags::APPEND
                | OFlags::CREATE
                | OFlags::EXCL
                | OFlags::NOFOLLOW
                | OFlags::CLOEXEC
                | OFlags::NONBLOCK,
            Mode::RUSR | Mode::WUSR,
        )?;
        regular(&fs::fstat(&fd)?)?;
        Ok(fd.into())
    }
    pub fn read(&self, id: &str) -> Result<File> {
        ensure!(valid_id(id));
        let name = format!("{id}.jsonl");
        let before = fs::statat(&self.0, name.as_str(), AtFlags::SYMLINK_NOFOLLOW)?;
        regular(&before)?;
        let fd = fs::openat(
            &self.0,
            name.as_str(),
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOFOLLOW,
            Mode::empty(),
        )?;
        let after = fs::fstat(&fd)?;
        regular(&after)?;
        ensure!((after.st_dev, after.st_ino) == (before.st_dev, before.st_ino));
        Ok(fd.into())
    }
}
