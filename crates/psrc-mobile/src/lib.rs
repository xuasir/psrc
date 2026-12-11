//! iOS 窄 ABI：JSON 入参/结果及显式释放，协议执行复用共享引擎。
use app_core::CancellationToken;
use psengine_discovery::{DdpPowerState, DiscoveryConfig, LanBroadcastHostDiscoveryScanner};
use psengine_registry::{
    RegistrationCommand, RegistrationEngine, RegistrationExecutionResult,
    StatefulRegistrationEngine,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    ffi::{c_char, CStr, CString},
    sync::{Arc, Mutex, OnceLock},
};
use zeroize::Zeroize;
mod logging;
mod remote;
mod session;
pub use session::{
    psrc_mobile_clock_ns, psrc_mobile_controller_config, psrc_mobile_controller_input,
    psrc_mobile_controller_motion_reset, psrc_mobile_microphone_pcm, psrc_mobile_microphone_reset,
    psrc_mobile_packet_free, psrc_mobile_session_poll, psrc_mobile_virtual_input,
    PSRCControllerInput, PSRCMediaPacket, PSRCVirtualInput, PSRCVirtualTouch,
};

struct Operation {
    token: CancellationToken,
    engine: Arc<StatefulRegistrationEngine>,
    stage: std::sync::atomic::AtomicU8,
    psn_failure: Mutex<Option<psengine_remote::signaling::PsnRequestFailure>>,
}
fn operations() -> &'static Mutex<HashMap<String, Arc<Operation>>> {
    static MAP: OnceLock<Mutex<HashMap<String, Arc<Operation>>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}
fn field<'a>(value: &'a Value, name: &str) -> Result<&'a str, String> {
    value[name].as_str().ok_or_else(|| "invalid_input".into())
}
fn invoke(input: &Value, op: &Operation) -> Result<Value, String> {
    match field(input, "action")? {
        "sessionOpen" => session::open(input, &op.token),
        action if action.starts_with("session") => session::invoke(input),
        "authorizationURL" => Ok(json!(
            app_psn::authorization_url(field(input, "state")?).map_err(|e| e.to_string())?
        )),
        "exchange" => Ok(serde_json::to_value(
            app_psn::PsnService::new()
                .map_err(|e| e.to_string())?
                .exchange(field(input, "callback")?, field(input, "state")?)
                .map_err(|e| e.to_string())?,
        )
        .unwrap()),
        "refresh" => Ok(serde_json::to_value(
            app_psn::PsnService::new()
                .map_err(|e| e.to_string())?
                .refresh(field(input, "refreshToken")?)
                .map_err(|e| e.to_string())?,
        )
        .unwrap()),
        "identity" => Ok(serde_json::to_value(
            app_psn::PsnService::new()
                .map_err(|e| e.to_string())?
                .identity(field(input, "accessToken")?)
                .map_err(|e| e.to_string())?,
        )
        .unwrap()),
        "devices" => Ok(serde_json::to_value(
            app_psn::PsnService::new()
                .map_err(|e| e.to_string())?
                .devices(field(input, "accessToken")?)
                .map_err(|e| e.to_string())?,
        )
        .unwrap()),
        "validateAddress" => Ok(json!(String::from(
            app_core::HostAddress::parse(field(input, "address")?)
                .map_err(|_| "invalid_address")?
        ))),
        "scan" => {
            let scanner = LanBroadcastHostDiscoveryScanner::new(DiscoveryConfig::default())
                .map_err(|_| "discovery_failed")?;
            let hosts = scanner
                .scan_responses(&op.token)
                .map_err(|_| "discovery_failed")?;
            Ok(json!(hosts.into_iter().map(lan_fact).collect::<Vec<_>>()))
        }
        "probeReady" => {
            let address = app_core::HostAddress::parse(field(input, "address")?)
                .map_err(|_| "invalid_address")?;
            let protocol = if field(input, "platform")? == "ps5" {
                psengine_discovery::DiscoveryProtocol::Ps5
            } else {
                psengine_discovery::DiscoveryProtocol::Ps4
            };
            psengine_discovery::probe_ready(&address, protocol, &op.token)
                .map(|ready| json!(ready))
                .map_err(|_| "discovery_failed".into())
        }
        "pair" => {
            let draft: psengine_registry::RegistrationRequestDraft =
                serde_json::from_str(field(input, "draft")?).map_err(|_| "invalid_input")?;
            let protocol = if draft.platform == app_core::HostPlatform::Ps5 {
                psengine_discovery::DiscoveryProtocol::Ps5
            } else {
                psengine_discovery::DiscoveryProtocol::Ps4
            };
            let address =
                app_core::HostAddress::parse(&draft.address).map_err(|_| "pairing_input")?;
            // 仅明确待机时要求开机；未收到 DDP 时仍由原注册传输判定可达性。
            if matches!(
                psengine_discovery::probe_power_state(&address, protocol, &op.token),
                Ok(DdpPowerState::Standby)
            ) {
                return Err("pairing_not_ready".into());
            }
            op.engine
                .execute(RegistrationCommand::Prepare { draft })
                .map_err(reg_error)?;
            if op.token.is_cancelled() {
                return Err("cancelled".into());
            }
            op.engine
                .execute(RegistrationCommand::SubmitPin {
                    pin: field(input, "pin")?.into(),
                })
                .map_err(reg_error)?;
            op.engine
                .execute(RegistrationCommand::SubmitCredentials {
                    payload: field(input, "account")?.into(),
                })
                .map_err(reg_error)?;
            match op
                .engine
                .execute(RegistrationCommand::Finalize)
                .map_err(reg_error)?
            {
                RegistrationExecutionResult::Completed(artifact) => {
                    Ok(serde_json::to_value(artifact).unwrap())
                }
                _ => Err("pairing_failed".into()),
            }
        }
        "pairRemote" => remote::pair(input, op),
        "wake" => {
            use psengine_discovery::{
                send_wakeup, DiscoveryProtocol, DiscoveryTarget, WakeupCredential, WakeupRequest,
            };
            let address = app_core::HostAddress::parse(field(input, "address")?)
                .map_err(|_| "invalid_address")?;
            let protocol = if field(input, "platform")? == "ps5" {
                DiscoveryProtocol::Ps5
            } else {
                DiscoveryProtocol::Ps4
            };
            use std::net::ToSocketAddrs;
            let host = address.as_str();
            let endpoint = if host.contains(':') {
                format!("[{host}]:{}", protocol.port())
            } else {
                format!("{host}:{}", protocol.port())
            };
            let target = endpoint
                .to_socket_addrs()
                .map_err(|_| "invalid_address")?
                .next()
                .ok_or("invalid_address")?;
            send_wakeup(&WakeupRequest {
                target: DiscoveryTarget::new(target, protocol),
                credential: WakeupCredential::from_registration_key(field(input, "key")?)
                    .map_err(|_| "invalid_credential")?,
            })
            .map_err(|_| "wake_failed")?;
            Ok(json!(true))
        }
        _ => Err("unsupported".into()),
    }
}
fn lan_fact(host: psengine_discovery::DdpHost) -> Value {
    let ps5 = host.platform == app_core::HostPlatform::Ps5;
    let tier = if ps5 {
        "ps5"
    } else {
        match host
            .system_version
            .as_deref()
            .and_then(|v| v.parse::<u64>().ok())
        {
            Some(v) if v < 7000000 => "ps4Below7",
            Some(v) if v < 8000000 => "ps4_7",
            _ => "ps4AtLeast8",
        }
    };
    let address = match host.source_scope_id {
        Some(scope) => format!("{}%{scope}", host.address),
        None => host.address.to_string(),
    };
    // LAN 注册与会话使用 TCP 9295，DDP 字段保留在发现层。
    json!({
        "id": format!("lan-{}", host.host_id),
        "nickname": host.host_name.unwrap_or_else(|| if ps5 { "PS5".into() } else { "PS4".into() }),
        "model": if ps5 { "ps5" } else { "ps4" },
        "firmwareTier": tier,
        "ipAddress": address,
        "hostIdentifier": host.host_id,
        "powerState": match host.power_state {
            DdpPowerState::Ready => "online",
            DdpPowerState::Standby => "standby",
            _ => "unknown",
        },
        "registrationPort": 9295,
        "protocolVersion": host.protocol_version.unwrap_or_default(),
        "runningAppName": host.running_app_name,
        "runningAppTitleID": host.running_app_title_id,
    })
}
fn reg_error(error: psengine_registry::RegistrationProtocolError) -> String {
    let detail = match &error {
        psengine_registry::RegistrationProtocolError::Network(message) => {
            format!("network={message}")
        }
        psengine_registry::RegistrationProtocolError::TransportRejected {
            status_code,
            application_reason,
            ..
        } => {
            let reason = application_reason
                .as_deref()
                .filter(|s| {
                    s.len() <= 16
                        && s.bytes()
                            .all(|b| b.is_ascii_hexdigit() || b == b'x' || b == b'X')
                })
                .unwrap_or("unknown");
            format!("http={status_code} reason={reason}")
        }
        _ => String::new(),
    };
    let code = match error {
        psengine_registry::RegistrationProtocolError::Cancelled => "cancelled",
        psengine_registry::RegistrationProtocolError::TransportRejected { .. } => {
            "pairing_rejected"
        }
        psengine_registry::RegistrationProtocolError::Timeout => "pairing_timeout",
        psengine_registry::RegistrationProtocolError::Network(_) => "pairing_network",
        psengine_registry::RegistrationProtocolError::InvalidResponse(_) => "pairing_response",
        psengine_registry::RegistrationProtocolError::InvalidInput(_) => "pairing_input",
        _ => "pairing_failed",
    };
    eprintln!("[pairing] error={code} {detail}");
    code.into()
}

/// # Safety
/// input 是有效的 NUL 结尾 UTF-8，返回值须通过 psrc_mobile_free 释放。
#[no_mangle]
pub unsafe extern "C" fn psrc_mobile_call(input: *const c_char) -> *mut c_char {
    let result = std::panic::catch_unwind(|| {
        logging::init();
        if input.is_null() {
            return json!({"error":"invalid_input"});
        }
        let bytes = CStr::from_ptr(input).to_bytes();
        if bytes.len() > 2 * 1024 * 1024 {
            return json!({"error":"invalid_input"});
        }
        let value: Value = match serde_json::from_slice(bytes) {
            Ok(v) => v,
            Err(_) => return json!({"error":"invalid_input"}),
        };
        let id = match field(&value, "operationID") {
            Ok(s) => s.to_owned(),
            Err(e) => return json!({"error":e}),
        };
        let operation = Arc::new(Operation {
            token: CancellationToken::default(),
            engine: Arc::new(StatefulRegistrationEngine::new()),
            stage: std::sync::atomic::AtomicU8::new(0),
            psn_failure: Mutex::new(None),
        });
        operations()
            .lock()
            .unwrap()
            .insert(id.clone(), operation.clone());
        let result = logging::Scope::new(&id, value["traceAttempt"].as_str())
            .enter(|| invoke(&value, &operation));
        operations().lock().unwrap().remove(&id);
        if operation.token.is_cancelled() {
            // 创建结果尚未交给平台时，取消负责同步回收注册表中的会话。
            if value["action"] == "sessionOpen" {
                if let Ok(opened) = &result {
                    if let Some(session_id) = opened["session"].as_u64() {
                        let _ = session::close(session_id, false);
                    }
                }
            }
            return json!({"error":"cancelled"});
        }
        let failure = operation
            .psn_failure
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone();
        response_envelope(result, failure)
    })
    .unwrap_or_else(|_| json!({"error":"internal"}));
    CString::new(result.to_string()).unwrap().into_raw()
}
fn response_envelope(
    result: Result<Value, String>,
    failure: Option<psengine_remote::signaling::PsnRequestFailure>,
) -> Value {
    match result {
        Ok(value) => json!({"result":value}),
        Err(error) => {
            let mut envelope = json!({"error":error});
            if let Some(failure) = failure {
                envelope["diagnostic"] = json!(failure);
            }
            envelope
        }
    }
}
/// # Safety
/// pointer 必须是 psrc_mobile_call 返回且尚未释放的值。
#[no_mangle]
pub unsafe extern "C" fn psrc_mobile_free(pointer: *mut c_char) {
    if !pointer.is_null() {
        let mut bytes = CString::from_raw(pointer).into_bytes_with_nul();
        bytes.zeroize();
    }
}
/// # Safety
/// id 是有效的 NUL 结尾 UTF-8 操作标识。
#[no_mangle]
pub unsafe extern "C" fn psrc_mobile_cancel(id: *const c_char) {
    if id.is_null() {
        return;
    }
    if let Ok(id) = CStr::from_ptr(id).to_str() {
        if let Some(op) = operations().lock().unwrap().get(id) {
            op.token.cancel();
            op.engine.request_cancel();
        }
    }
}

/// # Safety
/// id 为有效 NUL 结尾操作标识；返回仅配对阶段编号。
#[no_mangle]
pub unsafe extern "C" fn psrc_mobile_progress(id: *const c_char) -> u8 {
    if id.is_null() {
        return 0;
    }
    CStr::from_ptr(id)
        .to_str()
        .ok()
        .and_then(|id| {
            operations()
                .lock()
                .ok()?
                .get(id)
                .map(|op| op.stage.load(std::sync::atomic::Ordering::Relaxed))
        })
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_envelope_carries_service_diagnostics_and_keeps_legacy_results() {
        use psengine_remote::signaling::PsnRequestFailure;
        let failure = PsnRequestFailure {
            operation: "create_session",
            status: 403,
            service_code: Some("2182118".into()),
            response_kind: "json",
        };
        let result = response_envelope(Err("remote_service_403".into()), Some(failure.clone()));
        assert_eq!(result["error"], "remote_service_403");
        assert_eq!(result["diagnostic"]["operation"], "create_session");
        assert_eq!(result["diagnostic"]["serviceCode"], "2182118");
        assert_eq!(
            response_envelope(Err("pairing_network".into()), None),
            json!({"error":"pairing_network"})
        );
        assert_eq!(
            response_envelope(Ok(json!(true)), Some(failure)),
            json!({"result":true})
        );
    }

    #[test]
    fn standby_ddp_request_port_keeps_registration_on_9295() {
        let host = psengine_discovery::parse_ddp_response(
            b"HTTP/1.1 620 Server Standby\nhost-id:aabbccddeeff\nhost-request-port:997\ndevice-discovery-protocol-version:00030010\nsystem-version:14400005\n",
            "10.0.0.116".parse().unwrap(),
        ).unwrap();
        assert_eq!(host.host_request_port, Some(997));
        let fact = lan_fact(host);
        assert_eq!(fact["registrationPort"], 9295);
        assert_eq!(fact["powerState"], "standby");
        assert_eq!(fact["firmwareTier"], "ps5");
        assert_eq!(fact["ipAddress"], "10.0.0.116");
    }
}
