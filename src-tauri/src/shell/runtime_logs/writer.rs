use super::*;
use std::{
    fs::{self, File, OpenOptions},
    io::{BufWriter, Write},
    path::Path,
};

pub(super) struct Command {
    pub shutdown: bool,
    pub reply: mpsc::Sender<io::Result<()>>,
}
pub(super) struct Writer {
    directory: PathBuf,
    file: BufWriter<File>,
    path: Arc<Mutex<PathBuf>>,
    health: Arc<Health>,
    run_id: String,
    segment: u64,
    sequence: u64,
    bytes: u64,
    max_bytes: u64,
    retain: usize,
}

impl Writer {
    pub fn new(
        directory: &Path,
        max_bytes: u64,
        retain: usize,
        path: Arc<Mutex<PathBuf>>,
        health: Arc<Health>,
    ) -> io::Result<Self> {
        fs::create_dir_all(directory)?;
        let run_id = format!(
            "{}-{}",
            chrono::Utc::now().format("%Y%m%dT%H%M%S%fZ"),
            std::process::id()
        );
        let name = directory.join(format!("runtime-trace-{run_id}-0.jsonl"));
        let file = Self::open(&name)?;
        *path.lock().unwrap_or_else(|e| e.into_inner()) = name;
        let writer = Self {
            directory: directory.into(),
            file,
            path,
            health,
            run_id,
            segment: 0,
            sequence: 0,
            bytes: 0,
            max_bytes,
            retain: retain.max(1),
        };
        writer.prune()?;
        Ok(writer)
    }
    fn open(path: &Path) -> io::Result<BufWriter<File>> {
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        Ok(BufWriter::new(options.open(path)?))
    }
    pub fn run(&mut self, rows: mpsc::Receiver<Value>, control: mpsc::Receiver<Command>) {
        let mut last_flush = Instant::now();
        loop {
            match rows.recv_timeout(Duration::from_millis(100)) {
                Ok(row) => self.write_checked(row),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let _ = self.file.flush();
                    return;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if let Ok(command) = control.try_recv() {
                // 控制请求独立于数据队列；固定排空上限包含请求前已接纳的全部记录。
                for _ in 0..QUEUE_CAPACITY {
                    match rows.try_recv() {
                        Ok(row) => self.write_checked(row),
                        Err(_) => break,
                    }
                }
                self.write_checked(json!({"schemaVersion":1, "at":chrono::Utc::now().to_rfc3339(),
                    "event":"trace.checkpoint", "source":"logger", "payload":{
                    "shutdown":command.shutdown, "droppedRecords":self.health.dropped.load(Ordering::Relaxed),
                    "ioFailures":self.health.io_failures.load(Ordering::Relaxed)}}));
                let result = self
                    .file
                    .flush()
                    .and_then(|_| self.file.get_ref().sync_data());
                if result.is_err() {
                    self.health.io_failures.fetch_add(1, Ordering::Relaxed);
                }
                let _ = command.reply.send(result);
                if command.shutdown {
                    return;
                }
            }
            if last_flush.elapsed() >= Duration::from_millis(500) {
                if self.file.flush().is_err() {
                    self.health.io_failures.fetch_add(1, Ordering::Relaxed);
                }
                last_flush = Instant::now();
            }
        }
    }
    fn write_checked(&mut self, row: Value) {
        if self.write(row).is_err() {
            self.health.io_failures.fetch_add(1, Ordering::Relaxed);
        }
    }
    fn write(&mut self, mut row: Value) -> io::Result<()> {
        self.sequence += 1;
        row["seq"] = json!(self.sequence);
        row["runId"] = json!(self.run_id);
        let bytes = serde_json::to_vec(&row)?;
        if self.bytes > 0 && self.bytes + bytes.len() as u64 + 1 > self.max_bytes {
            self.file.flush()?;
            self.segment += 1;
            let name = self.directory.join(format!(
                "runtime-trace-{}-{}.jsonl",
                self.run_id, self.segment
            ));
            self.file = Self::open(&name)?;
            *self.path.lock().unwrap_or_else(|e| e.into_inner()) = name;
            self.bytes = 0;
            self.prune()?;
        }
        self.file.write_all(&bytes)?;
        self.file.write_all(b"\n")?;
        self.bytes += bytes.len() as u64 + 1;
        Ok(())
    }
    fn prune(&self) -> io::Result<()> {
        let current = self.path.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mut files: Vec<_> = fs::read_dir(&self.directory)?
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .filter(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                name.starts_with("runtime-trace-") && name.ends_with(".jsonl")
            })
            .map(|entry| {
                (
                    entry.metadata().and_then(|m| m.modified()).ok(),
                    entry.path(),
                )
            })
            .collect();
        files.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let remove = files.len().saturating_sub(self.retain);
        for (_, path) in files
            .into_iter()
            .filter(|(_, p)| *p != current)
            .take(remove)
        {
            fs::remove_file(path)?;
        }
        Ok(())
    }
}
