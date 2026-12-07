pub mod profiles;
pub mod rpc;
pub mod service;

pub use service::SettingsService;

use async_trait::async_trait;
use std::sync::Arc;

#[async_trait]
pub trait SettingsProvider: Send + Sync {
    fn get_snapshot(&self) -> app_core::SettingsSnapshot;
    fn get_profiles(&self) -> profiles::ProfilesSnapshot {
        profiles::ProfilesSnapshot::initial(&crate::mods::session::player::PlayerConfig::default())
    }
    fn update_profiles(
        &self,
        _profiles: profiles::ProfilesSnapshot,
    ) -> crate::error::AppResult<profiles::ProfilesSnapshot> {
        Err(crate::error::AppError::Internal("档案保存不可用".into()))
    }
    fn update_profile_config(
        &self,
        _target: &str,
        _config: crate::mods::session::player::PlayerConfig,
        _warning: u32,
        _stats: bool,
    ) -> crate::error::AppResult<profiles::ProfilesSnapshot> {
        Err(crate::error::AppError::Internal(
            "档案配置保存不可用".into(),
        ))
    }
    fn create_profile(&self, _name: &str) -> crate::error::AppResult<profiles::ProfilesSnapshot> {
        Err(crate::error::AppError::Internal("档案创建不可用".into()))
    }
    fn select_profile(&self, _id: &str) -> crate::error::AppResult<profiles::ProfilesSnapshot> {
        Err(crate::error::AppError::Internal("档案切换不可用".into()))
    }
    fn delete_profile(&self, _id: &str) -> crate::error::AppResult<profiles::ProfilesSnapshot> {
        Err(crate::error::AppError::Internal("档案删除不可用".into()))
    }
    fn export_settings(&self) -> crate::error::AppResult<String> {
        Err(crate::error::AppError::Internal("配置导出不可用".into()))
    }
    fn import_settings(&self, _json: &str) -> crate::error::AppResult<()> {
        Err(crate::error::AppError::Internal("配置导入不可用".into()))
    }
    fn update(
        &self,
        _settings: app_core::SettingsSnapshot,
    ) -> crate::error::AppResult<app_core::SettingsSnapshot> {
        Err(crate::error::AppError::Internal(
            "设置保存端口不可用".into(),
        ))
    }
}

pub type SettingsProviderRef = Arc<dyn SettingsProvider>;
