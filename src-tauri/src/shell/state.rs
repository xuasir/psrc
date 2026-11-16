use crate::mods;

#[derive(Clone)]
pub struct AppState {
    pub app_state: mods::app_state::AppStateProviderRef,
    pub hosts: mods::hosts::HostsProviderRef,
    pub session: mods::session::SessionProviderRef,
    pub session_transport: mods::session::SessionTransportIngressRef,
    pub session_transport_sender: mods::session::SessionTransportEventSenderRef,
    pub settings: mods::settings::SettingsProviderRef,
}
