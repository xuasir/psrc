//! 完整远程对端共用的映射记录器。
use psengine_remote::holepunch::{MappingFuture, PortMappingProvider};
use std::{
    net::SocketAddr,
    sync::Mutex,
    time::{Duration, Instant},
};
#[derive(Default)]
pub(super) struct Mapping {
    pub(super) added: Mutex<Vec<SocketAddr>>,
    pub(super) deleted: Mutex<Vec<SocketAddr>>,
}
impl PortMappingProvider for Mapping {
    fn add<'a>(
        &'a self,
        local: SocketAddr,
        lease: Duration,
        _: Instant,
        _: &'a app_core::CancellationToken,
    ) -> MappingFuture<'a, SocketAddr> {
        Box::pin(async move {
            assert_eq!(lease, Duration::from_secs(120));
            self.added.lock().unwrap().push(local);
            Ok(local)
        })
    }
    fn delete(&self, local: SocketAddr, _: Instant) -> MappingFuture<'_, ()> {
        Box::pin(async move {
            self.deleted.lock().unwrap().push(local);
            Ok(())
        })
    }
}
