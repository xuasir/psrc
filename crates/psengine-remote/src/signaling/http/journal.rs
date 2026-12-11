//! 创建责任的提交前日志，规格见 docs/protocol/psn-signaling.md。
use super::*;
use serde::{Deserialize, Serialize};

/// 宿主负责原子替换和进程锁；快照最多64KiB，排除协议密钥和授权令牌。
pub trait CreationStore: Send + Sync {
    fn load(&self) -> Result<Option<Vec<u8>>>;
    fn store(&self, snapshot: &[u8]) -> Result<()>;
}

/// 一次宿主连接开始时已有的无 UUID 记录。自动重连沿用同一份快照。
#[derive(Clone, Default)]
pub struct CreationHistory(Vec<String>);

impl CreationHistory {
    pub fn before_connection(client: &PsnClient) -> Self {
        Self(
            client
                .pending_creations()
                .into_iter()
                .filter(|record| record.submitted && record.candidates.is_empty())
                .map(|record| record.push_context)
                .collect(),
        )
    }

    pub(in crate::signaling) fn can_defer(&self, record: &PendingCreation) -> bool {
        record.submitted && record.candidates.is_empty() && self.0.contains(&record.push_context)
    }
}
#[derive(Default)]
pub(super) struct CreationJournal {
    pub records: Vec<PendingCreation>,
    pub active: Vec<String>,
    store: Option<Arc<dyn CreationStore>>,
    dirty: bool,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    version: u8,
    account_id: u64,
    records: Vec<PendingCreation>,
}
impl CreationJournal {
    fn persist(&mut self, account_id: u64) -> Result<()> {
        if let Some(store) = &self.store {
            let bytes = serde_json::to_vec(&Snapshot {
                version: 1,
                account_id,
                records: self.records.clone(),
            })
            .map_err(|_| RemoteError::CreationStorage("日志序列化".into()))?;
            self.dirty = true;
            store.store(&bytes)?;
        }
        self.dirty = false;
        Ok(())
    }
    fn record_mut(&mut self, context: &str) -> Result<&mut PendingCreation> {
        self.records
            .iter_mut()
            .find(|r| r.push_context == context)
            .ok_or(RemoteError::Phase("创建日志责任缺失"))
    }
    fn pending(&self) -> Vec<PendingCreation> {
        self.records
            .iter()
            .filter(|r| !self.active.contains(&r.push_context))
            .cloned()
            .collect()
    }
}
impl PsnClient {
    pub fn has_creation_store(&self) -> bool {
        self.journal
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .store
            .is_some()
    }
    /// 连接启动前配置；宿主存储保持账号文件的排他锁。
    pub fn attach_creation_store(&self, store: Arc<dyn CreationStore>) -> Result<()> {
        let _permit = self
            .creation_gate
            .try_acquire()
            .map_err(|_| RemoteError::Phase("创建期间禁止替换日志"))?;
        let mut journal = self.journal.lock().unwrap_or_else(|e| e.into_inner());
        if journal.store.is_some() || !journal.records.is_empty() || !journal.active.is_empty() {
            return Err(RemoteError::Phase("日志已配置或已有创建责任"));
        }
        let records = match store.load()? {
            None => Vec::new(),
            Some(bytes) => {
                if bytes.len() > 65536 {
                    return Err(RemoteError::CreationStorage("日志大小超限".into()));
                }
                let snapshot: Snapshot = serde_json::from_slice(&bytes)
                    .map_err(|_| RemoteError::CreationStorage("日志格式无效".into()))?;
                if snapshot.version != 1
                    || snapshot.account_id != self.account_id
                    || snapshot.records.len() > 8
                {
                    return Err(RemoteError::CreationStorage(
                        "日志版本、账号或预算无效".into(),
                    ));
                }
                let mut contexts = Vec::new();
                for record in &snapshot.records {
                    validate_record(record)?;
                    if contexts.contains(&record.push_context) {
                        return Err(RemoteError::CreationStorage("重复创建关联值".into()));
                    }
                    contexts.push(record.push_context.clone());
                }
                snapshot.records
            }
        };
        journal.records = records;
        journal.store = Some(store);
        Ok(())
    }
    pub fn pending_creations(&self) -> Vec<PendingCreation> {
        self.journal
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending()
    }
    pub(in crate::signaling) fn flush_creation_journal(&self) -> Result<()> {
        let mut journal = self.journal.lock().unwrap_or_else(|e| e.into_inner());
        if journal.dirty {
            journal.persist(self.account_id)?;
        }
        Ok(())
    }
    pub(in crate::signaling) fn begin_creation(&self, context: &str) -> Result<()> {
        uuid(context)?;
        let mut journal = self.journal.lock().unwrap_or_else(|e| e.into_inner());
        if journal.records.len() >= 8 || journal.records.iter().any(|r| r.push_context == context) {
            return Err(RemoteError::Backpressure);
        }
        let mut record = PendingCreation::new(context);
        record.submitted = false;
        journal.records.push(record);
        journal.active.push(context.into());
        journal.persist(self.account_id)
    }
    pub(in crate::signaling) fn submit_creation(&self, context: &str) -> Result<()> {
        let mut journal = self.journal.lock().unwrap_or_else(|e| e.into_inner());
        journal.record_mut(context)?.submitted = true;
        journal.persist(self.account_id)
    }
    pub(in crate::signaling) fn observe_creation(
        &self,
        context: &str,
        id: &str,
        confirmed: bool,
    ) -> Result<()> {
        let mut journal = self.journal.lock().unwrap_or_else(|e| e.into_inner());
        let record = journal.record_mut(context)?;
        record.candidate(id)?;
        if confirmed && !record.confirmed.iter().any(|old| old == id) {
            record.confirmed.push(id.into());
        }
        journal.persist(self.account_id)
    }
    pub(in crate::signaling) fn confirm_historical_notice(
        &self,
        contexts: &[String],
        id: &str,
    ) -> Result<()> {
        let mut journal = self.journal.lock().unwrap_or_else(|e| e.into_inner());
        let mut changed = false;
        for context in contexts {
            if journal.active.contains(context) {
                continue;
            }
            if let Some(record) = journal
                .records
                .iter_mut()
                .find(|r| &r.push_context == context)
            {
                if record.submitted && !record.confirmed.iter().any(|old| old == id) {
                    record.candidate(id)?;
                    record.confirmed.push(id.into());
                    changed = true;
                }
            }
        }
        if changed {
            journal.persist(self.account_id)?;
        }
        Ok(())
    }
    pub(in crate::signaling) fn creation_record(&self, context: &str) -> Option<PendingCreation> {
        self.journal
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .records
            .iter()
            .find(|r| r.push_context == context)
            .cloned()
    }
    pub(in crate::signaling) fn remember_creation(&self, pending: PendingCreation) -> Result<()> {
        validate_record(&pending)?;
        let mut journal = self.journal.lock().unwrap_or_else(|e| e.into_inner());
        let context = pending.push_context.clone();
        if let Some(old) = journal
            .records
            .iter_mut()
            .find(|r| r.push_context == context)
        {
            for id in &pending.candidates {
                old.candidate(id)?;
            }
            for id in &pending.confirmed {
                if !old.confirmed.contains(id) {
                    old.confirmed.push(id.clone());
                }
            }
            old.submitted |= pending.submitted;
        } else {
            if journal.records.len() >= 8 {
                return Err(RemoteError::Backpressure);
            }
            journal.records.push(pending);
        }
        journal.active.retain(|id| id != &context);
        journal.persist(self.account_id)
    }
    pub(in crate::signaling) fn finish_creation(&self, context: &str) -> Result<()> {
        let mut journal = self.journal.lock().unwrap_or_else(|e| e.into_inner());
        journal.records.retain(|r| r.push_context != context);
        journal.active.retain(|id| id != context);
        journal.persist(self.account_id)
    }
    pub async fn recover_creations(
        &self,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<()> {
        let _permit = self.creation_permit(deadline, token).await?;
        match self
            .recover_creations_locked(&CreationHistory::default(), deadline, token)
            .await?
        {
            Some(pending) => Err(pending.missing_evidence()),
            None => Ok(()),
        }
    }
    pub(in crate::signaling) async fn recover_creations_locked(
        &self,
        history: &CreationHistory,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<Option<PendingCreation>> {
        self.flush_creation_journal()?;
        let mut deferred = None;
        for mut record in self.pending_creations() {
            let result = if !record.submitted {
                Ok(true)
            } else {
                self.reconcile_creation(&mut record, deadline, token).await
            };
            match result {
                Ok(true) => self.finish_creation(&record.push_context)?,
                Ok(false) if history.can_defer(&record) => {
                    deferred.get_or_insert(record);
                }
                Ok(false) => return Ok(Some(record)),
                Err(error) => {
                    self.remember_creation(record.clone())?;
                    return Err(RemoteError::CleanupPending {
                        push_context: record.push_context,
                        cause: Box::new(error),
                    });
                }
            }
        }
        Ok(deferred)
    }
}
fn validate_record(record: &PendingCreation) -> Result<()> {
    let valid = || -> Result<()> {
        uuid(&record.push_context)?;
        if record.candidates.len() > 8
            || record.confirmed.len() > 8
            || (!record.submitted && !record.candidates.is_empty())
        {
            return Err(RemoteError::Backpressure);
        }
        let mut ids: Vec<&String> = Vec::new();
        for id in &record.candidates {
            uuid(id)?;
            if ids.contains(&id) {
                return Err(RemoteError::Invalid("重复候选UUID"));
            }
            ids.push(id);
        }
        ids.clear();
        for id in &record.confirmed {
            if !record.candidates.contains(id) || ids.contains(&id) {
                return Err(RemoteError::Identity);
            }
            ids.push(id);
        }
        Ok(())
    };
    valid().map_err(|_| RemoteError::CreationStorage("创建记录无效".into()))
}
