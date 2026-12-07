//! 可选映射的有限租期与释放，规格见 docs/protocol/holepunch.md。
use super::bounded;
use crate::{RemoteError, Result};
use app_core::CancellationToken;
use std::{
    future::Future,
    net::SocketAddr,
    pin::Pin,
    sync::Arc,
    time::{Duration, Instant},
};
pub type MappingFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;
pub trait PortMappingProvider: Send + Sync {
    fn add<'a>(
        &'a self,
        local: SocketAddr,
        lease: Duration,
        deadline: Instant,
        token: &'a CancellationToken,
    ) -> MappingFuture<'a, SocketAddr>;
    fn delete(&self, local: SocketAddr, deadline: Instant) -> MappingFuture<'_, ()>;
}
pub struct MappingLease {
    provider: Arc<dyn PortMappingProvider>,
    local: SocketAddr,
    external: SocketAddr,
    pending: bool,
    renew_at: Instant,
    runtime: tokio::runtime::Handle,
}
impl std::fmt::Debug for MappingLease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MappingLease")
            .field("local", &self.local)
            .field("external", &self.external)
            .finish()
    }
}
impl MappingLease {
    pub(crate) async fn acquire(
        provider: Arc<dyn PortMappingProvider>,
        local: SocketAddr,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<Self> {
        // 请求提交前即持有清理责任，回包丢失仍能按已知端口删除。
        let mut owner = Self {
            provider,
            local,
            external: local,
            pending: true,
            renew_at: Instant::now() + Duration::from_secs(60),
            runtime: tokio::runtime::Handle::current(),
        };
        let result = bounded(
            owner
                .provider
                .add(local, Duration::from_secs(120), deadline, token),
            deadline,
            token,
        )
        .await;
        match result {
            Ok(external)
                if super::usable(external)
                    && external.is_ipv4()
                    && external.port() == local.port() =>
            {
                owner.external = external;
                owner.renew_at = Instant::now() + Duration::from_secs(60);
                Ok(owner)
            }
            other => {
                if matches!(other, Err(RemoteError::Gateway(_))) {
                    owner.pending = false;
                }
                owner.release().await?;
                Err(other.err().unwrap_or(RemoteError::Invalid("UPnP映射结果")))
            }
        }
    }
    pub fn external(&self) -> SocketAddr {
        self.external
    }
    /// 宿主传入单调时间便于预算验证；续租沿用原端点和provider。
    pub async fn renew_if_due(
        &mut self,
        now: Instant,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<()> {
        if token.is_cancelled() {
            return Err(RemoteError::Cancelled);
        }
        if !self.pending {
            return Err(RemoteError::Phase("映射已释放"));
        }
        if now < self.renew_at {
            return Ok(());
        }
        let external = bounded(
            self.provider
                .add(self.local, Duration::from_secs(120), deadline, token),
            deadline,
            token,
        )
        .await?;
        if external != self.external {
            return Err(RemoteError::Invalid("映射续租端点变化"));
        }
        self.renew_at = now + Duration::from_secs(60);
        Ok(())
    }
    pub async fn release(&mut self) -> Result<()> {
        if !self.pending {
            return Ok(());
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        let result = bounded(
            self.provider.delete(self.local, deadline),
            deadline,
            &CancellationToken::default(),
        )
        .await;
        // 显式释放完成有限尝试，失败交给调用方；Drop只兜底尚未释放的所有权。
        self.pending = false;
        result.map_err(|cause| RemoteError::MappingCleanup {
            local: self.local,
            cause: Box::new(cause),
        })
    }
}
impl Drop for MappingLease {
    fn drop(&mut self) {
        if self.pending {
            {
                let runtime = self.runtime.clone();
                let provider = self.provider.clone();
                let local = self.local;
                runtime.spawn(async move {
                    let deadline = Instant::now() + Duration::from_secs(3);
                    let _ = bounded(
                        provider.delete(local, deadline),
                        deadline,
                        &CancellationToken::default(),
                    )
                    .await;
                });
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Mutex,
    };
    #[derive(Default)]
    struct Mapper {
        calls: Mutex<Vec<Duration>>,
        changed: AtomicBool,
        deletes: AtomicUsize,
    }
    impl PortMappingProvider for Mapper {
        fn add<'a>(
            &'a self,
            local: SocketAddr,
            lease: Duration,
            _: Instant,
            _: &'a CancellationToken,
        ) -> MappingFuture<'a, SocketAddr> {
            Box::pin(async move {
                self.calls.lock().unwrap().push(lease);
                let mut result = local;
                if self.changed.load(Ordering::SeqCst) {
                    result.set_port(local.port() + 1);
                }
                Ok(result)
            })
        }
        fn delete(&self, _: SocketAddr, _: Instant) -> MappingFuture<'_, ()> {
            Box::pin(async move {
                self.deletes.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
        }
    }
    #[tokio::test]
    async fn renewal_keeps_original_endpoint_and_cancel_suppresses_add() {
        let mapper = Arc::new(Mapper::default());
        let token = CancellationToken::default();
        let mut lease = MappingLease::acquire(
            mapper.clone(),
            "127.0.0.1:40000".parse().unwrap(),
            Instant::now() + Duration::from_secs(1),
            &token,
        )
        .await
        .unwrap();
        let later = Instant::now() + Duration::from_secs(61);
        lease
            .renew_if_due(later, Instant::now() + Duration::from_secs(1), &token)
            .await
            .unwrap();
        lease
            .renew_if_due(later, Instant::now() + Duration::from_secs(1), &token)
            .await
            .unwrap();
        assert_eq!(
            *mapper.calls.lock().unwrap(),
            vec![Duration::from_secs(120); 2]
        );
        mapper.changed.store(true, Ordering::SeqCst);
        assert!(matches!(
            lease
                .renew_if_due(
                    later + Duration::from_secs(61),
                    Instant::now() + Duration::from_secs(1),
                    &token
                )
                .await,
            Err(RemoteError::Invalid("映射续租端点变化"))
        ));
        token.cancel();
        assert!(matches!(
            lease
                .renew_if_due(
                    later + Duration::from_secs(122),
                    Instant::now() + Duration::from_secs(1),
                    &token
                )
                .await,
            Err(RemoteError::Cancelled)
        ));
        assert_eq!(mapper.calls.lock().unwrap().len(), 3);
        lease.release().await.unwrap();
        assert_eq!(mapper.deletes.load(Ordering::SeqCst), 1);
    }
    #[tokio::test]
    async fn mapping_drop_from_foreign_thread_uses_owning_runtime() {
        let mapper = Arc::new(Mapper::default());
        let lease = MappingLease::acquire(
            mapper.clone(),
            "127.0.0.1:40000".parse().unwrap(),
            Instant::now() + Duration::from_secs(1),
            &CancellationToken::default(),
        )
        .await
        .unwrap();
        std::thread::spawn(move || drop(lease)).join().unwrap();
        tokio::time::timeout(Duration::from_secs(1), async {
            while mapper.deletes.load(Ordering::SeqCst) == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert_eq!(mapper.deletes.load(Ordering::SeqCst), 1);
    }
}
