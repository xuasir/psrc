use crate::{error::AppResult, shell::runtime_logs};
use psrc_media::diagnostics::Event;
use serde_json::json;

impl super::worker::PlayerState {
    pub(super) fn warning(&mut self, message: impl ToString) {
        self.snapshot.warning = Some(message.to_string().chars().take(2000).collect());
    }
}

pub(super) fn action_result(generation: u64, action: &str, result: &AppResult<()>) {
    runtime_logs::record(
        "player.action-result",
        "player",
        json!({
            "generation":generation, "action":action,
            "result":result.as_ref().map(|_| "ok").unwrap_or_else(|error| error.code()),
            "fault":result.as_ref().err().map(runtime_logs::failure_summary),
        }),
    );
}

pub(super) fn audio_negotiation(
    generation: u64,
    info: &psengine_takion::protocol::StreamInfo,
    config: &super::PlayerConfig,
) {
    let Ok(audio) = info.validate_media() else {
        return;
    };
    let format = |value: psengine_takion::launch::AudioFormat| {
        json!({
            "channels":value.channels, "bits":value.bits, "rate":value.rate,
            "frameSamples":value.frame_samples, "layout":value.layout,
        })
    };
    // 每次实际媒体配置记录一次，扩展类型保留原值供专用手柄音效取证。
    runtime_logs::record(
        "player.audio-negotiation",
        "media",
        json!({
            "generation":generation,
            "primary":format(audio.primary),
            "extensions":audio.channels.iter().map(|channel| json!({
                "kind":channel.kind, "format":format(channel.format), "rawPcm":channel.raw_pcm,
            })).collect::<Vec<_>>(),
            "customInput":config.input_device_id.is_some(),
            "customOutput":config.output_device_id.is_some(),
        }),
    );
}

pub(super) fn native_event(generation: u64, event: &Event) {
    // 首帧走限频播放快照；失败保留事件实际代次，迟到事件可与当前代次比较。
    let payload = match event {
        Event::Presented(_) => return,
        Event::DecoderRejected { generation, frame } => {
            json!({"kind":"decoderRejected", "generation":generation, "frame":frame})
        }
        Event::Failed {
            generation,
            message,
        } => {
            json!({"kind":"failed", "generation":generation, "category":runtime_logs::failure_category(message)})
        }
        Event::Warning(message) => {
            json!({"kind":"warning", "generation":generation, "category":runtime_logs::failure_category(message)})
        }
        Event::MicrophoneMuted(muted) => {
            json!({"kind":"microphoneMuted", "generation":generation, "muted":muted})
        }
    };
    runtime_logs::record("native.event", "media", payload);
}

pub(super) fn ended(generation: u64, error: Option<&str>) {
    runtime_logs::record(
        "player.end",
        "player",
        json!({"generation":generation,
        "result":if error.is_some() {"failed"} else {"ended"},
        "category":error.map(runtime_logs::failure_category),
        "fault":error.map(runtime_logs::diagnostic_summary)}),
    );
}

pub(super) fn stalled(generation: u64, attempt: u8) {
    runtime_logs::record(
        "player.video-stalled",
        "media",
        json!({"generation":generation, "attempt":attempt,
        "fault":runtime_logs::diagnostic_summary("媒体呈现持续停滞超过 10 秒")}),
    );
}

pub(super) fn audio_channel(generation: u64, metadata: &serde_json::Value) {
    if metadata["event"] != "audioChannelPending" {
        return;
    }
    let mut payload = json!({"generation":generation});
    for key in ["kind", "codec", "unitSize", "rate", "channels"] {
        if let Some(value) = metadata[key].as_u64() {
            payload[key] = json!(value);
        }
    }
    if let Some(raw) = metadata["rawPcm"].as_bool() {
        payload["rawPcm"] = json!(raw);
    }
    runtime_logs::record("player.audio-channel", "media", payload);
}

pub(super) fn recovery(generation: u64, metadata: &serde_json::Value) {
    if metadata["event"] != "videoRecovery" {
        return;
    }
    let mut payload = json!({"generation":generation});
    for key in ["start", "end", "received", "required", "ageMs", "attempt"] {
        if let Some(value) = metadata[key].as_u64() {
            payload[key] = json!(value);
        }
    }
    if let Some(reason @ ("assembly" | "gap" | "bitstream" | "reference" | "decoder" | "idr")) =
        metadata["reason"].as_str()
    {
        use std::{
            sync::{Mutex, OnceLock},
            time::{Duration, Instant},
        };
        static LAST: OnceLock<Mutex<(u64, [Option<Instant>; 6])>> = OnceLock::new();
        let index = [
            "assembly",
            "gap",
            "bitstream",
            "reference",
            "decoder",
            "idr",
        ]
        .iter()
        .position(|v| *v == reason)
        .unwrap();
        let now = Instant::now();
        let mut last = LAST
            .get_or_init(|| Mutex::new((0, [None; 6])))
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if last.0 != generation {
            *last = (generation, [None; 6]);
        }
        if last.1[index].is_some_and(|at| now.duration_since(at) < Duration::from_secs(1)) {
            return;
        }
        last.1[index] = Some(now);
        drop(last);
        payload["reason"] = json!(reason);
        runtime_logs::record("player.video-recovery", "media", payload);
    }
}
