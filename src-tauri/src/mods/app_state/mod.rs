pub mod rpc;
pub mod service;

pub use service::{AppStateService, PingPayload};

use async_trait::async_trait;
use std::sync::Arc;

#[async_trait]
pub trait AppStateProvider: Send + Sync {
    fn get_version(&self) -> String;
    fn get_identity(&self) -> app_core::AppIdentity;
    fn ping(&self, message: &str) -> PingPayload;
}

pub type AppStateProviderRef = Arc<dyn AppStateProvider>;
