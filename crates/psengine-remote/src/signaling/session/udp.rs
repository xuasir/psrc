//! PSN双轮信令与真实UDP准备衔接，规格见 docs/protocol/holepunch.md。
use super::*;
use crate::holepunch::{
    HolePunchConfig, PortMappingProvider, PreparedCandidates, ProbeIdentity, PunchedSocket,
};
use std::{future::Future, net::IpAddr};
impl PsnSession {
    /// addresses为空时按STUN出口确定IPv4/IPv6接口；每轮保持同一会话身份。
    pub async fn establish_udp(
        &mut self,
        port: RemotePort,
        identity: ProbeIdentity,
        addresses: Vec<IpAddr>,
        config: HolePunchConfig,
        mapping: Option<Arc<dyn PortMappingProvider>>,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<PunchedSocket> {
        let prepared = self
            .prepare_udp(identity, addresses, &config, mapping, deadline, token)
            .await?;
        self.establish_prepared_udp(port, prepared, &config, deadline, token)
            .await
    }
    /// 控制候选在启动主机前准备；原对象继续承担协商、探测与回收。
    pub async fn prepare_udp(
        &mut self,
        identity: ProbeIdentity,
        addresses: Vec<IpAddr>,
        config: &HolePunchConfig,
        mapping: Option<Arc<dyn PortMappingProvider>>,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<PreparedCandidates> {
        let operation = CancellationToken::default();
        let result = self
            .drive_udp(
                async {
                    if addresses.is_empty() {
                        PreparedCandidates::prepare_routes(
                            identity, config, mapping, deadline, &operation,
                        )
                        .await
                    } else {
                        PreparedCandidates::prepare(
                            identity, addresses, config, mapping, deadline, &operation,
                        )
                        .await
                    }
                },
                deadline,
                token,
                &operation,
                PreparedCandidates::close,
            )
            .await;
        if result.is_err() {
            let _ = self.close().await;
        }
        result
    }
    pub async fn establish_prepared_udp(
        &mut self,
        port: RemotePort,
        prepared: PreparedCandidates,
        config: &HolePunchConfig,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<PunchedSocket> {
        let operation = CancellationToken::default();
        let result = async {
            let remote = match self
                .offer(port, prepared.description(), deadline, token)
                .await
            {
                Ok(remote) => remote,
                Err(error) => {
                    prepared.close().await?;
                    return Err(error);
                }
            };
            log::info!(
                "PSN连接阶段：port={port:?} stage=punch_start candidates={}",
                remote.candidates.len()
            );
            let mut socket = match self
                .drive_udp(
                    prepared.punch(&remote, config, deadline, &operation),
                    deadline,
                    token,
                    &operation,
                    PunchedSocket::close,
                )
                .await
            {
                Ok(socket) => {
                    log::info!(
                        "PSN连接阶段：port={port:?} stage=punch_done sent={} received={}",
                        socket.stats.sent,
                        socket.stats.received
                    );
                    socket
                }
                Err(error) => {
                    log::warn!("PSN候选探测失败：port={port:?} stage=punch_failed cause={error}");
                    return Err(error);
                }
            };
            let accepted = async {
                self.accept_verified(port, socket.proof(), deadline, token)
                    .await?;
                self.drive_udp(
                    socket.confirm_after_accept(config, deadline, &operation),
                    deadline,
                    token,
                    &operation,
                    |_| async { Ok(()) },
                )
                .await?;
                token
                    .commit_if_active(|| self.mark_established(port))
                    .ok_or(RemoteError::Cancelled)?
            }
            .await;
            if let Err(error) = accepted {
                socket.close().await?;
                return Err(error);
            }
            Ok(socket)
        }
        .await;
        if result.is_err() {
            let _ = self.close().await;
        }
        result
    }
    async fn drive_udp<T, C: Future<Output = Result<()>>>(
        &mut self,
        future: impl Future<Output = Result<T>>,
        deadline: Instant,
        token: &CancellationToken,
        operation: &CancellationToken,
        cleanup: impl FnOnce(T) -> C,
    ) -> Result<T> {
        tokio::pin!(future);
        let error = loop {
            if let Err(error) = crate::holepunch::check(deadline, token) {
                break error;
            }
            tokio::select! {
                result=&mut future=>return result,
                _=tokio::time::sleep(Duration::from_millis(10))=>{},
            }
            // HTTP回复完整await，避免在UDP提交时取消已消费的通知。
            if let Err(error) = self
                .poll_during(deadline, Duration::from_millis(50), token)
                .await
            {
                break error;
            }
        };
        // 通知失败也驱动原future结束，等待其中的映射释放；已准备结果同样回收。
        operation.cancel();
        match future.await {
            Ok(value) => cleanup(value).await?,
            Err(cleanup @ RemoteError::MappingCleanup { .. }) => return Err(cleanup),
            Err(_) => {}
        }
        Err(error)
    }
}
