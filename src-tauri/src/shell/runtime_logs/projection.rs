use super::*;
static SAMPLES: OnceLock<Mutex<std::collections::HashMap<String, (Value, Instant)>>> =
    OnceLock::new();

pub(super) fn project(name: &str, value: &Value) -> Option<Value> {
    // 每类事件只复制明确安全的字段，账号/主机身份、键盘文本和错误原文留在业务界面。
    let keys: &[&str] = match name {
        "playbackUpdated" => &[
            "phase",
            "generation",
            "route",
            "supported",
            "firstMedia",
            "loginPinIncorrect",
            "displayProhibited",
            "microphoneMuted",
            "microphonePending",
            "retryAttempts",
            "statistics",
            "counters",
            "rttMs",
            "bitrateKbps",
            "droppedPackets",
        ],
        "sessionUpdated" => &["phase", "controlReady", "resumeAvailable"],
        "registrationUpdated" => &["sessionPhase"],
        "remotePairingUpdated" => &["stage"],
        "discoveryStatusChanged" => &["running", "generation"],
        "accountUpdated" => &["signedIn", "authorizing", "expiresAt"],
        "hostsUpdated" => {
            return Some(json!({"hosts":value.as_array()?.iter().map(|host|
            json!({"platform":host["platform"], "kind":host["kind"], "state":host["state"]})).collect::<Vec<_>>()}));
        }
        _ => return None,
    };
    let mut result = serde_json::Map::new();
    for key in keys {
        if let Some(field) = value.get(*key) {
            result.insert((*key).into(), field.clone());
        }
    }
    result.insert(
        "hasError".into(),
        json!(
            value.get("error").is_some_and(|v| !v.is_null())
                || (name == "remotePairingUpdated" && value["stage"] == "failed")
        ),
    );
    result.insert(
        "hasWarning".into(),
        json!(value.get("warning").is_some_and(|v| !v.is_null())),
    );
    if name == "playbackUpdated" {
        let config = &value["config"];
        result.insert("config".into(), json!({"width":config["width"], "height":config["height"],
            "fps":config["fps"], "codec":config["codec"], "mode":config["mode"],
            "bitrateKbps":config["bitrateKbps"], "aspect":config["aspect"], "preset":config["preset"],
            "volume":config["volume"], "audioMuted":config["audioMuted"],
            "audioBufferMs":config["audioBufferMs"], "voiceProcessing":config["voiceProcessing"],
            "forceSdr":config["forceSdr"], "displayP3":config["displayP3"], "sharpening":config["sharpening"],
            "startMicUnmuted":config["startMicUnmuted"], "requestIdrOnFecFailure":config["requestIdrOnFecFailure"],
            "maxReportedLoss":config["maxReportedLoss"],
            "customOutput":config.get("outputDeviceId").is_some_and(|v| !v.is_null()),
            "customInput":config.get("inputDeviceId").is_some_and(|v| !v.is_null())}));
        result.insert(
            "keyboardOpen".into(),
            json!(value.get("keyboardText").is_some_and(|v| !v.is_null())),
        );
    }
    if name == "registrationUpdated" {
        result.insert("phase".into(), value["registration"]["phase"].clone());
    }
    if name == "sessionUpdated" {
        result.insert("recovery".into(), json!({"interrupted":value["recovery"]["interrupted"],
            "resumeAttempt":value["recovery"]["resumeAttempt"], "resumeAttemptLimit":value["recovery"]["resumeAttemptLimit"]}));
        if value["phase"] == "error" {
            if let Some(message) = value["message"].as_str() {
                result.insert("fault".into(), super::diagnostic_summary(message));
            }
        }
    }
    Some(Value::Object(result))
}

pub(super) fn record(name: &str, value: &Value) {
    if LOGS.get().is_none() {
        return;
    }
    let Some(payload) = project(name, value) else {
        return;
    };
    let mut key = payload.clone();
    for field in [
        "statistics",
        "counters",
        "rttMs",
        "bitrateKbps",
        "droppedPackets",
    ] {
        key.as_object_mut().expect("event projection").remove(field);
    }
    let now = Instant::now();
    let mut samples = SAMPLES
        .get_or_init(|| Mutex::new(Default::default()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if samples.get(name).is_some_and(|(old, time)| {
        *old == key && now.duration_since(*time) < Duration::from_secs(1)
    }) {
        return;
    }
    samples.insert(name.into(), (key, now));
    drop(samples);
    super::record(name, "backend", payload);
}
