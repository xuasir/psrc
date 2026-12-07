use crate::mods;

#[derive(Clone)]
pub struct AppState {
    pub(crate) background_tasks: std::sync::Arc<app_core::BackgroundTasks>,
    pub(crate) shutdown_started: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub(crate) shutdown_finished: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub(crate) exit_approved: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub app_state: mods::app_state::AppStateProviderRef,
    pub hosts: mods::hosts::HostsProviderRef,
    pub session: mods::session::SessionProviderRef,
    pub session_transport: mods::session::SessionTransportIngressRef,
    pub session_transport_sender: mods::session::SessionTransportEventSenderRef,
    pub settings: mods::settings::SettingsProviderRef,
    pub controllers: std::sync::Arc<mods::controllers::ControllerService>,
    pub account: std::sync::Arc<mods::account::AccountService>,
}
