use crate::mods;

#[derive(Clone)]
pub struct AppState {
    pub app_state: mods::app_state::AppStateProviderRef,
}
