//! PSN准备、凭据事务、双socket与原控制/媒体状态机组合。
use super::*;
use crate::remote::{RemoteCleanup, RemoteConnector, RemoteEvent, RemoteTarget, RemoteTask};
use app_core::{RemotePlayProtocolProfile as Profile, SessionPhase};
use psengine_ctrl::{ControlSessionCommand as Command, ControlSessionStartRequest};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RemoteStage {
    PreparingControl,
    Control,
    PreparingData,
    AwaitingIdentity,
    Probing,
    Switching,
    Media,
    Interrupted,
    StartUnconfirmed,
}
pub(super) struct RemoteState {
    target: RemoteTarget,
    host_name: String,
    stage: RemoteStage,
    attempts: u32,
    task: Option<RemoteTask>,
}
impl<A: SessionAdapter + SessionAdapterExt> SessionService<A> {
    pub fn clear_remote(&mut self) -> Result<(), SessionError> {
        if self.remote.is_some()
            || !matches!(
                self.snapshot.phase,
                SessionPhase::Idle | SessionPhase::Error
            )
        {
            return Err(SessionError::InvalidOperation(
                "结束当前会话后可清理远程账号".into(),
            ));
        }
        if self
            .remote_retiring
            .iter()
            .any(|cleanup| !cleanup.finished())
        {
            return Err(SessionError::InvalidOperation(
                "远程资源正在清理，完成后可切换账号".into(),
            ));
        }
        self.remote_connector = None;
        Ok(())
    }
    pub fn configure_remote(&mut self, connector: RemoteConnector) -> Result<(), SessionError> {
        if self.remote.is_some()
            || !matches!(
                self.snapshot.phase,
                SessionPhase::Idle | SessionPhase::Error
            )
        {
            return Err(SessionError::InvalidOperation(
                "结束会话后可配置远程连接器".into(),
            ));
        }
        self.remote_connector = Some(connector);
        Ok(())
    }
    pub fn connect_remote(
        &mut self,
        host_id: String,
        device: Option<[u8; 32]>,
    ) -> Result<app_core::SessionActionResult, SessionError> {
        if !matches!(
            self.snapshot.phase,
            SessionPhase::Idle | SessionPhase::Error
        ) || self.remote.is_some()
        {
            return Err(SessionError::InvalidOperation(
                "结束当前会话后可开始远程连接".into(),
            ));
        }
        let host = self.adapter.resolve_connection_target(&host_id)?;
        let profile = match host.platform {
            app_core::HostPlatform::Ps4 => Profile::Ps4V10,
            app_core::HostPlatform::Ps5 => Profile::Ps5V1,
            _ => {
                return Err(SessionError::InvalidOperation(
                    "远程连接需要明确主机平台".into(),
                ))
            }
        };
        let target = RemoteTarget {
            host_id: host.id,
            profile,
            device,
        };
        let task = self.start_remote_task(target.clone())?;
        self.stop_media();
        self.control_engine
            .execute(Command::Disconnect)
            .map_err(Self::map_control_error)?;
        self.remote = Some(RemoteState {
            target,
            host_name: host.name,
            stage: RemoteStage::PreparingControl,
            attempts: 0,
            task: Some(task),
        });
        self.set_remote_preparing();
        Ok(self.accepted())
    }
    fn start_remote_task(&mut self, target: RemoteTarget) -> Result<RemoteTask, SessionError> {
        self.remote_retiring.retain(|cleanup| !cleanup.finished());
        if self.remote_retiring.len() >= 4 {
            return Err(SessionError::InvalidOperation(
                "远程资源正在回收，等待清理完成后连接".into(),
            ));
        }
        self.remote_connector
            .as_ref()
            .ok_or(SessionError::Unavailable)?
            .start(target)
            .map_err(SessionError::InvalidOperation)
    }
    fn set_remote_preparing(&mut self) {
        let remote = self.remote.as_ref().unwrap();
        self.snapshot.phase = SessionPhase::Connecting;
        self.snapshot.control_ready = false;
        self.snapshot.active_host_id = Some(remote.target.host_id.clone());
        self.snapshot.pending_host_id = self.snapshot.active_host_id.clone();
        self.snapshot.recovery.interrupted = false;
        self.snapshot.recovery.resume_attempt = remote.attempts;
        self.snapshot.recovery.resume_attempt_limit = 3;
        self.snapshot.recovery.interruption_reason = None;
        self.snapshot.message = Some("正在准备PSN远程控制端口与自动注册".into());
        self.media_probe = None;
        self.media_info = None;
        self.control_events.clear();
        self.latest_launch_request = None;
        self.bump_updated_at();
    }
    pub(super) fn resume_remote(&mut self) -> Result<app_core::SessionActionResult, SessionError> {
        let remote = self.remote.as_ref().ok_or(SessionError::Unavailable)?;
        let manual_start = remote.stage == RemoteStage::StartUnconfirmed;
        if !manual_start && (remote.stage != RemoteStage::Interrupted || remote.attempts >= 3) {
            return Err(SessionError::InvalidOperation(
                "远程中断后可恢复，最多尝试三次".into(),
            ));
        }
        let task = self.start_remote_task(remote.target.clone())?;
        let remote = self.remote.as_mut().unwrap();
        remote.attempts = if manual_start { 0 } else { remote.attempts + 1 };
        remote.stage = RemoteStage::PreparingControl;
        remote.task = Some(task);
        self.control_engine
            .execute(Command::Disconnect)
            .map_err(Self::map_control_error)?;
        self.set_remote_preparing();
        Ok(self.accepted())
    }
    pub(super) fn stop_remote(&mut self) {
        if let Some(remote) = &mut self.remote {
            if let Some(task) = remote.task.take() {
                self.remote_retiring.retain(|cleanup| !cleanup.finished());
                self.remote_retiring.push(task.stop());
            }
            remote.stage = RemoteStage::Interrupted;
            self.latest_launch_request = None;
        }
    }
    /// 取出清理确认对象供宿主退出时在领域锁外等待。
    pub fn take_remote_cleanup(&mut self) -> Vec<RemoteCleanup> {
        std::mem::take(&mut self.remote_retiring)
    }
    /// 账号切换保留领域的清理确认对象，超时后继续等待原有清理链。
    pub fn pending_remote_cleanup(&self) -> Vec<RemoteCleanup> {
        self.remote_retiring
            .iter()
            .filter(|cleanup| !cleanup.finished())
            .cloned()
            .collect()
    }
    pub fn poll_remote_signal(&mut self) -> Result<app_core::SessionActionResult, SessionError> {
        let event = self
            .remote
            .as_ref()
            .and_then(|remote| remote.task.as_ref())
            .and_then(RemoteTask::poll);
        if let Some(event) = event {
            if let Err(error) = self.apply_remote_event(event) {
                self.remote_failed(error.to_string());
            }
            self.bump_updated_at();
        }
        Ok(self.accepted())
    }
    fn apply_remote_event(&mut self, event: RemoteEvent) -> Result<(), SessionError> {
        match event {
            RemoteEvent::ControlPrepared(result) => {
                let remote = self.remote.as_ref().ok_or(SessionError::Unavailable)?;
                if remote.stage != RemoteStage::PreparingControl
                    || result.artifact.host_id != remote.target.host_id
                {
                    return Err(SessionError::InvalidOperation(
                        "远程控制结果阶段或身份冲突".into(),
                    ));
                }
                let token = remote
                    .task
                    .as_ref()
                    .ok_or(SessionError::Unavailable)?
                    .token
                    .clone();
                if token.is_cancelled() {
                    return Err(SessionError::RegistrationCancelled);
                }
                let record = Self::to_registration_record(&result.artifact);
                let peer = result
                    .socket
                    .peer_addr()
                    .map_err(|e| SessionError::InvalidOperation(e.to_string()))?;
                let mut host = self
                    .adapter
                    .resolve_connection_target(&remote.target.host_id)?;
                host.address = Some(peer.ip().to_string());
                let mut launch =
                    Self::to_launch_request(host, &record).ok_or(SessionError::Unavailable)?;
                launch
                    .target
                    .as_mut()
                    .ok_or(SessionError::Unavailable)?
                    .session_port = peer.port();
                let saved = self
                    .registration_sink
                    .persist_registration_record_cancellable(
                        &result.artifact.host_id,
                        &record,
                        &token,
                    )?;
                let rudp = self
                    .remote_connector
                    .as_ref()
                    .ok_or(SessionError::Unavailable)?
                    .rudp_config();
                self.control_engine
                    .install_registered_socket(result.socket, rudp, result.next_handshake)
                    .map_err(Self::map_control_error)?;
                self.latest_registration_record = Some(saved);
                self.latest_launch_request = Some(launch.clone());
                self.snapshot.registration = Self::to_registration_snapshot(
                    psengine_registry::RegistrationExecutionResult::Completed(result.artifact),
                );
                self.snapshot.registration_host_id = self.snapshot.registration.host_id.clone();
                self.remote.as_mut().unwrap().stage = RemoteStage::Control;
                let execution = self
                    .control_engine
                    .execute(Command::Start(ControlSessionStartRequest {
                        launch_request: launch,
                        host_name: self.remote.as_ref().unwrap().host_name.clone(),
                    }))
                    .map_err(Self::map_control_error)?;
                self.apply_control_execution(execution);
            }
            RemoteEvent::DataPrepared(socket) => {
                if self.remote.as_ref().ok_or(SessionError::Unavailable)?.stage
                    != RemoteStage::PreparingData
                {
                    return Err(SessionError::InvalidOperation(
                        "远程数据结果阶段冲突".into(),
                    ));
                }
                self.media_engine
                    .install_remote_socket(socket)
                    .map_err(|e| SessionError::InvalidOperation(e.to_string()))?;
                if self.snapshot.control_ready {
                    self.start_remote_probe()?;
                } else {
                    self.remote.as_mut().unwrap().stage = RemoteStage::AwaitingIdentity;
                    self.control_engine
                        .remote_data_port_ready()
                        .map_err(Self::map_control_error)?;
                }
            }
            RemoteEvent::Failed(reason) => self.remote_failed(reason),
            RemoteEvent::StartUnconfirmed(reason) => {
                self.remote_failed(reason);
                self.remote.as_mut().ok_or(SessionError::Unavailable)?.stage =
                    RemoteStage::StartUnconfirmed;
                self.snapshot.recovery.interrupted = false;
            }
        }
        Ok(())
    }
    pub(super) fn remote_control_ready(&mut self) -> Result<(), SessionError> {
        match self.remote.as_ref().ok_or(SessionError::Unavailable)?.stage {
            RemoteStage::PreparingData => Ok(()),
            RemoteStage::AwaitingIdentity => self.start_remote_probe(),
            _ => self.request_remote_data_port(),
        }
    }
    fn start_remote_probe(&mut self) -> Result<(), SessionError> {
        let context = self
            .control_engine
            .control_context()
            .ok_or(SessionError::Unavailable)?;
        self.remote.as_mut().ok_or(SessionError::Unavailable)?.stage = RemoteStage::Probing;
        self.start_media_after_control(&context)
    }
    pub(super) fn request_remote_data_port(&mut self) -> Result<(), SessionError> {
        let remote = self.remote.as_mut().ok_or(SessionError::Unavailable)?;
        if remote.stage != RemoteStage::Control || !self.media_engine.enabled() {
            return Err(SessionError::InvalidOperation(
                "远程控制就绪需要装配媒体引擎".into(),
            ));
        }
        remote
            .task
            .as_ref()
            .ok_or(SessionError::Unavailable)?
            .request_data()
            .map_err(SessionError::InvalidOperation)?;
        remote.stage = RemoteStage::PreparingData;
        self.snapshot.message = Some("正在协商远程数据端口".into());
        Ok(())
    }
    pub(super) fn remote_probed(&mut self) -> Result<(), SessionError> {
        let remote = self.remote.as_mut().ok_or(SessionError::Unavailable)?;
        if remote.stage != RemoteStage::Probing {
            return Err(SessionError::InvalidOperation("等待远程数据探测".into()));
        }
        self.control_engine
            .request_remote_switch()
            .map_err(Self::map_control_error)?;
        remote.stage = RemoteStage::Switching;
        self.snapshot.message = Some("远程数据探测完成，等待控制切换ACK".into());
        Ok(())
    }
    pub(super) fn remote_switch_acknowledged(&mut self) -> Result<(), SessionError> {
        let remote = self.remote.as_mut().ok_or(SessionError::Unavailable)?;
        if remote.stage != RemoteStage::Switching {
            return Err(SessionError::InvalidOperation("远程切换ACK阶段冲突".into()));
        }
        self.media_engine
            .activate_remote()
            .map_err(|e| SessionError::InvalidOperation(e.to_string()))?;
        remote.stage = RemoteStage::Media;
        self.snapshot.message = Some("远程切换已确认，正在启动媒体协议".into());
        Ok(())
    }
    pub(super) fn remote_media_ready(&mut self) -> Result<(), SessionError> {
        let remote = self.remote.as_mut().ok_or(SessionError::Unavailable)?;
        if remote.stage != RemoteStage::Media {
            return Err(SessionError::InvalidOperation(
                "远程媒体就绪阶段冲突".into(),
            ));
        }
        remote.attempts = 0;
        self.snapshot.recovery.resume_attempt = 0;
        Ok(())
    }
    pub(super) fn remote_failed(&mut self, reason: String) {
        self.stop_remote();
        self.stop_media();
        let _ = self.control_engine.execute(Command::Disconnect);
        self.control_engine.restore_lan_transport();
        self.snapshot.phase = SessionPhase::Error;
        self.snapshot.control_ready = false;
        self.snapshot.message = Some(reason.clone());
        if let Some(remote) = &self.remote {
            self.snapshot.recovery.interrupted = remote.attempts < 3;
            self.snapshot.recovery.resume_attempt = remote.attempts;
            self.snapshot.recovery.resume_attempt_limit = 3;
            self.snapshot.recovery.interruption_reason = Some(reason);
        }
    }
    pub(super) fn preserve_remote_recovery(&mut self) {
        if let Some(remote) = &self.remote {
            self.snapshot.recovery.resume_attempt = remote.attempts;
            if remote.stage == RemoteStage::Interrupted {
                self.snapshot.recovery.interrupted = remote.attempts < 3;
            }
        }
    }
}
