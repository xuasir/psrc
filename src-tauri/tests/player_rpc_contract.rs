use psrc_lib::mods::{
    hosts::rpc::HostsCommand,
    session::{
        player::{ConnectionRoute, PlaybackSnapshot, PlayerAction, PlayerConfig},
        rpc::SessionCommand,
    },
};
use serde_json::json;

#[test]
fn frontend_host_and_remote_fields_select_the_requested_target() {
    let host: HostsCommand = serde_json::from_value(json!({
        "method": "getById", "params": {"hostId": "paired-console"}
    }))
    .unwrap();
    assert!(matches!(host, HostsCommand::GetById { host_id } if host_id == "paired-console"));
    let readiness: HostsCommand = serde_json::from_value(json!({
        "method": "probeReady", "params": {"hostId": "manual-console"}
    }))
    .unwrap();
    assert!(
        matches!(readiness, HostsCommand::ProbeReady { host_id } if host_id == "manual-console")
    );
    let session: SessionCommand = serde_json::from_value(json!({
        "method": "startStreaming", "params": {
            "hostId": "paired-console", "route": "psn", "deviceId": "remote-target"
        }
    }))
    .unwrap();
    match session {
        SessionCommand::StartStreaming {
            host_id,
            route,
            device_id,
            config,
        } => {
            assert_eq!(host_id, "paired-console");
            assert_eq!(route, ConnectionRoute::Psn);
            assert_eq!(device_id.as_deref(), Some("remote-target"));
            assert!(config.is_none());
        }
        _ => panic!("前端串流入口应解析为正式播放器请求"),
    }
}

#[test]
fn frontend_action_keeps_generation_and_standby_intent() {
    let request: SessionCommand = serde_json::from_value(json!({
        "method": "playerAction", "params": {
            "generation": 42, "request": {"action": "stop", "putToSleep": true}
        }
    }))
    .unwrap();
    assert!(matches!(
        request,
        SessionCommand::PlayerAction {
            generation: 42,
            request: PlayerAction::Stop { put_to_sleep: true }
        }
    ));
    let signal: SessionCommand = serde_json::from_value(json!({
        "method": "applyControlSignal", "params": {
            "signalType": "loginPinRequested", "pinIncorrect": true
        }
    }))
    .unwrap();
    assert!(matches!(signal, SessionCommand::ApplyControlSignal {
        signal_type, pin_incorrect: Some(true), ..
    } if signal_type == "loginPinRequested"));
}

#[test]
fn snapshot_exposes_frontend_statistics_and_persisted_config() {
    let snapshot = serde_json::to_value(PlaybackSnapshot::default()).unwrap();
    assert_eq!(snapshot["microphoneMuted"], true);
    assert_eq!(snapshot["statistics"]["cpuPixelCopies"], 0);
    assert_eq!(snapshot["statistics"]["receiveSubmitP95Ms"], 0.0);
    let config: PlayerConfig = serde_json::from_value(snapshot["config"].clone()).unwrap();
    config.validate().unwrap();
    assert_eq!(config.bitrate_kbps, 20000);
    assert_eq!(config.audio_buffer_ms, 24);
    assert_eq!(config.mode, psrc_media::stream::MediaMode::AudioAndVideo);
}
