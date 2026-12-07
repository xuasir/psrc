//! 应用数据目录的账号创建日志；规格见 docs/protocol/psn-signaling.md。
use super::CreationStore;
use crate::{RemoteError, Result};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
static SERIAL: AtomicU64 = AtomicU64::new(0);
pub struct FileCreationStore {
    path: PathBuf,
    temp_prefix: String,
    _lock: File,
}
struct PendingFile(PathBuf);
impl Drop for PendingFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
fn storage(error: std::io::Error) -> RemoteError {
    RemoteError::CreationStorage(error.to_string())
}
fn private_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}
impl FileCreationStore {
    pub fn open(directory: PathBuf, account: u64) -> Result<Self> {
        if account == 0 {
            return Err(RemoteError::Identity);
        }
        fs::create_dir_all(&directory).map_err(storage)?;
        let path = directory.join(format!("psn-creations-{account}.json"));
        // 锁文件保持稳定路径；进程终止后系统释放排他锁。
        let lock = private_options()
            .read(true)
            .create(true)
            .truncate(false)
            .open(directory.join(format!("psn-creations-{account}.lock")))
            .map_err(storage)?;
        lock.try_lock()
            .map_err(|_| RemoteError::CreationStorage("该账号日志由其他客户端或进程持有".into()))?;
        let temp_prefix = format!(".psrc-creation-{account}-");
        // 排他锁取得后回收该账号被中断的同目录临时写入。
        for entry in fs::read_dir(&directory).map_err(storage)? {
            let entry = entry.map_err(storage)?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with(&temp_prefix) && name.ends_with(".tmp") {
                fs::remove_file(entry.path()).map_err(storage)?;
            }
        }
        Ok(Self {
            path,
            temp_prefix,
            _lock: lock,
        })
    }
}
impl CreationStore for FileCreationStore {
    fn load(&self) -> Result<Option<Vec<u8>>> {
        let mut file = match File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(storage(error)),
        };
        let mut bytes = Vec::new();
        Read::by_ref(&mut file)
            .take(65537)
            .read_to_end(&mut bytes)
            .map_err(storage)?;
        if bytes.len() > 65536 {
            return Err(RemoteError::CreationStorage("日志大小超限".into()));
        }
        Ok(Some(bytes))
    }
    fn store(&self, snapshot: &[u8]) -> Result<()> {
        if snapshot.len() > 65536 {
            return Err(RemoteError::CreationStorage("日志大小超限".into()));
        }
        let directory = self.path.parent().unwrap();
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
        let temp = directory.join(format!(
            "{}{}-{serial}.tmp",
            self.temp_prefix,
            std::process::id()
        ));
        let mut file = private_options()
            .create_new(true)
            .open(&temp)
            .map_err(storage)?;
        let pending = PendingFile(temp);
        file.write_all(snapshot)
            .and_then(|_| file.sync_all())
            .map_err(storage)?;
        drop(file);
        fs::rename(&pending.0, &self.path).map_err(storage)?;
        #[cfg(unix)]
        File::open(directory)
            .and_then(|file| file.sync_all())
            .map_err(storage)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Directory(PathBuf);
    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn creation_store_replaces_snapshot_bounds_reads_and_holds_account_lock() {
        let dir = Directory(std::env::temp_dir().join(format!(
            "psrc-creation-store-{}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        )));
        fs::create_dir_all(&dir.0).unwrap();
        let abandoned = dir.0.join(".psrc-creation-123-0-0.tmp");
        let other_temp = dir.0.join(".psrc-creation-456-0-0.tmp");
        fs::write(&abandoned, b"interrupted").unwrap();
        fs::write(&other_temp, b"other account").unwrap();
        let store = FileCreationStore::open(dir.0.clone(), 123).unwrap();
        assert!(!abandoned.exists());
        assert!(other_temp.exists());
        assert!(FileCreationStore::open(dir.0.clone(), 123).is_err());
        let _other = FileCreationStore::open(dir.0.clone(), 456).unwrap();
        assert!(!other_temp.exists());
        assert_eq!(store.load().unwrap(), None);
        store.store(b"first").unwrap();
        store.store(b"second").unwrap();
        assert_eq!(store.load().unwrap(), Some(b"second".to_vec()));
        assert!(store.store(&vec![0; 65537]).is_err());
        fs::write(&store.path, vec![0; 65537]).unwrap();
        assert!(store.load().is_err());
        store.store(b"restored").unwrap();
        let blocked = FileCreationStore::open(dir.0.clone(), 789).unwrap();
        fs::create_dir(&blocked.path).unwrap();
        assert!(blocked.store(b"failed replacement").is_err());
        assert!(fs::read_dir(&dir.0).unwrap().all(|entry| !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".tmp")));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&store.path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        drop(store);
        assert_eq!(
            FileCreationStore::open(dir.0.clone(), 123)
                .unwrap()
                .load()
                .unwrap(),
            Some(b"restored".to_vec())
        );
    }
}
