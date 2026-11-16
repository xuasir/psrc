pub mod rpc;
pub mod service;

pub use service::SettingsService;

use async_trait::async_trait;
use std::sync::Arc;

#[async_trait]
pub trait SettingsProvider: Send + Sync {
    fn get_snapshot(&self) -> app_core::SettingsSnapshot;
}

pub type SettingsProviderRef = Arc<dyn SettingsProvider>;
