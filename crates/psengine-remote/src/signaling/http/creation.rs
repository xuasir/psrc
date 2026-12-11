//! 创建关联值与有界归属清理，规格见 docs/protocol/psn-signaling.md。
use super::*;
use std::sync::{atomic::AtomicBool, Mutex};
use tokio::sync::OwnedSemaphorePermit;
#[derive(Default)]
pub(in crate::signaling) struct CreateObservation {
    pub context: String,
    pub submitted: AtomicBool,
    pub id: Mutex<Option<String>>,
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PendingCreation {
    pub push_context: String,
    pub candidates: Vec<String>,
    pub confirmed: Vec<String>,
    pub submitted: bool,
}
impl PendingCreation {
    pub(in crate::signaling) fn missing_evidence(&self) -> RemoteError {
        RemoteError::CleanupPending {
            push_context: self.push_context.clone(),
            cause: Box::new(RemoteError::CreationUnverified),
        }
    }
    pub(in crate::signaling) fn new(push_context: &str) -> Self {
        Self {
            push_context: push_context.into(),
            candidates: Vec::new(),
            confirmed: Vec::new(),
            submitted: true,
        }
    }
    pub(in crate::signaling) fn candidate(&mut self, id: &str) -> Result<()> {
        uuid(id)?;
        if !self.candidates.iter().any(|old| old == id) {
            if self.candidates.len() >= 8 {
                return Err(RemoteError::Backpressure);
            }
            self.candidates.push(id.into());
        }
        Ok(())
    }
}
impl PsnClient {
    pub(in crate::signaling) async fn session_slot(
        &self,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<OwnedSemaphorePermit> {
        bounded(
            "等待PSN会话名额",
            async {
                self.session_slots
                    .clone()
                    .acquire_owned()
                    .await
                    .map_err(|_| RemoteError::Phase("会话预算关闭"))
            },
            deadline,
            token,
        )
        .await
    }
    pub(in crate::signaling) async fn creation_permit(
        &self,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<OwnedSemaphorePermit> {
        bounded(
            "等待创建PSN会话",
            async {
                self.creation_gate
                    .clone()
                    .acquire_owned()
                    .await
                    .map_err(|_| RemoteError::Phase("创建入口关闭"))
            },
            deadline,
            token,
        )
        .await
    }
    /// 候选仅用于查询；DELETE需通过本次关联值和账号的快照归属验证。
    pub async fn retry_creation(
        &self,
        push_context: &str,
        candidates: &[String],
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<()> {
        uuid(push_context)?;
        if candidates.len() > 8 {
            return Err(RemoteError::Backpressure);
        }
        let _permit = self.creation_permit(deadline, token).await?;
        self.flush_creation_journal()?;
        let mut pending = self
            .pending_creations()
            .into_iter()
            .find(|p| p.push_context == push_context)
            .ok_or(RemoteError::Phase("待清理创建记录缺失"))?;
        for id in candidates {
            pending.candidate(id)?;
        }
        self.remember_creation(pending.clone())?;
        let result = self
            .reconcile_creation(&mut pending, deadline, token)
            .await
            .and_then(|complete| {
                if complete {
                    Ok(())
                } else {
                    Err(RemoteError::CreationUnverified)
                }
            });
        if result.is_ok() {
            self.finish_creation(push_context)?;
        } else {
            self.remember_creation(pending)?;
        }
        result
    }
    pub(in crate::signaling) async fn reconcile_creation(
        &self,
        pending: &mut PendingCreation,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<bool> {
        let mut complete = false;
        for id in pending.candidates.clone() {
            complete |= self
                .reconcile_candidate(pending, &id, deadline, token)
                .await?;
        }
        Ok(complete)
    }
    pub(in crate::signaling) async fn reconcile_candidate(
        &self,
        pending: &mut PendingCreation,
        id: &str,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<bool> {
        // 创建响应、带原 context 的认证推送或先前快照已确认此 UUID。
        if pending.confirmed.iter().any(|old| old == id) {
            self.delete(id, deadline, token).await?;
            return Ok(true);
        }
        match self.snapshot(&id, true, deadline, token).await {
            Err(RemoteError::Service(404)) => return Ok(false),
            Err(error) => return Err(error),
            Ok(snapshot) => {
                if !owns(&snapshot, &id, self.account_id, &pending.push_context)? {
                    return Ok(false);
                }
            }
        }
        let mut updated = pending.clone();
        updated.candidate(id)?;
        if !updated.confirmed.iter().any(|old| old == id) {
            updated.confirmed.push(id.into());
        }
        self.remember_creation(updated.clone())?;
        *pending = updated;
        self.delete(id, deadline, token).await?;
        Ok(true)
    }
    pub(in crate::signaling) async fn close_owned(
        &self,
        id: &str,
        push_context: &str,
        deadline: Instant,
    ) -> Result<()> {
        let mut pending = PendingCreation::new(push_context);
        pending.candidate(id)?;
        pending.confirmed.push(id.into());
        self.remember_creation(pending)?;
        let token = CancellationToken::default();
        if let Err(error) = self.delete(id, deadline, &token).await {
            return Err(RemoteError::CleanupPending {
                push_context: push_context.into(),
                cause: Box::new(error),
            });
        }
        self.finish_creation(push_context)
    }
}
fn owns(snapshot: &Value, id: &str, owner: u64, context: &str) -> Result<bool> {
    let sessions = snapshot["remotePlaySessions"]
        .as_array()
        .filter(|list| list.len() <= 64)
        .ok_or(RemoteError::Invalid("归属快照会话列表"))?;
    for session in sessions {
        if session["sessionId"].as_str() != Some(id) {
            continue;
        }
        let members = session["members"]
            .as_array()
            .filter(|list| list.len() <= 64)
            .ok_or(RemoteError::Invalid("归属快照成员"))?;
        for member in members {
            if member.get("accountId").map(account).transpose()? != Some(owner) {
                continue;
            }
            if member["pushContexts"].as_array().is_some_and(|contexts| {
                contexts.len() <= 16
                    && contexts
                        .iter()
                        .any(|c| c["pushContextId"].as_str() == Some(context))
            }) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
