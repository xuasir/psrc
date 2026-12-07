use app_core::SettingsSnapshot;

#[test]
fn legacy_settings_keep_existing_values_and_gain_desktop_defaults() {
    let settings: SettingsSnapshot = serde_json::from_value(serde_json::json!({
        "theme": "light", "language": "zh-CN", "windowMode": "fullscreen",
        "videoResolution": "720p", "videoFps": 30
    }))
    .unwrap();
    assert_eq!(settings.theme, "light");
    assert_eq!(settings.window_mode, "fullscreen");
    assert_eq!(settings.startup_page, "hosts");
    assert!(!settings.streamer_mode);

    let mut changed = settings;
    changed.startup_page = "remote".into();
    changed.streamer_mode = true;
    let loaded: SettingsSnapshot =
        serde_json::from_slice(&serde_json::to_vec(&changed).unwrap()).unwrap();
    assert_eq!(loaded, changed);
}
