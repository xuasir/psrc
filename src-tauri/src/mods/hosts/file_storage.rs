use app_hosts::{HostRepoError, HostStorage};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_TEMP_FILE: AtomicU64 = AtomicU64::new(0);

pub(super) struct FileHostStorage {
    path: PathBuf,
}

impl FileHostStorage {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

struct PendingFile(PathBuf);

impl Drop for PendingFile {
    fn drop(&mut self) {
        let _result = fs::remove_file(&self.0);
    }
}

impl HostStorage for FileHostStorage {
    fn load(&self) -> Result<Option<Vec<u8>>, HostRepoError> {
        match fs::read(&self.path) {
            Ok(bytes) => {
                if let Some(migrated) = app_hosts::migrate_legacy_demo_snapshot(&bytes)? {
                    // 同目录保存可恢复的原快照，再提交迁移结果。
                    let backup = self.path.with_file_name("hosts.before-demo-cleanup.json");
                    if !backup.exists() {
                        FileHostStorage::new(backup).store(&bytes)?;
                    }
                    self.store(&migrated)?;
                    Ok(Some(migrated))
                } else {
                    Ok(Some(bytes))
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(HostRepoError::Unavailable),
        }
    }

    fn store(&self, snapshot: &[u8]) -> Result<(), HostRepoError> {
        let parent = self
            .path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(parent).map_err(|_| HostRepoError::Unavailable)?;
        for _ in 0..32 {
            let serial = NEXT_TEMP_FILE.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!(".psrc-hosts-{}-{serial}.tmp", std::process::id()));
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = match options.open(&path) {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(_) => return Err(HostRepoError::Unavailable),
            };
            let pending = PendingFile(path);
            let written = file.write_all(snapshot).and_then(|_| file.sync_all());
            // Windows 替换文件前先关闭句柄；同目录替换是本次提交点。
            drop(file);
            written.map_err(|_| HostRepoError::Unavailable)?;
            fs::rename(&pending.0, &self.path).map_err(|_| HostRepoError::Unavailable)?;
            return Ok(());
        }
        Err(HostRepoError::Unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestDirectory(PathBuf);
    impl Drop for TestDirectory {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn file_storage_replaces_snapshots_and_cleans_failed_submission() {
        let serial = NEXT_TEMP_FILE.fetch_add(1, Ordering::Relaxed);
        let directory = TestDirectory(
            std::env::temp_dir().join(format!("psrc-storage-test-{}-{serial}", std::process::id())),
        );
        fs::create_dir(&directory.0).unwrap();
        let storage = FileHostStorage::new(directory.0.join("hosts.json"));
        assert_eq!(storage.load().unwrap(), None);
        storage.store(b"first").unwrap();
        storage.store(b"second").unwrap();
        assert_eq!(storage.load().unwrap(), Some(b"second".to_vec()));
        let blocked = directory.0.join("blocked");
        fs::create_dir(&blocked).unwrap();
        let failed = FileHostStorage::new(blocked);
        assert!(matches!(
            failed.store(b"candidate"),
            Err(HostRepoError::Unavailable)
        ));
        assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 2);
    }
}
