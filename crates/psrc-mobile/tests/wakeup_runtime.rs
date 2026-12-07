//! 注册响应原字节 → 移动唤醒 ABI → 真实 UDP；保护密钥跨阶段的编码契约。
use app_core::HostPlatform;
use psengine_ctrl::{build_session_request, SessionRequestBuildInput};
use psengine_registry::{parse_lan_response_artifact, parse_response_envelope_from_header_text};
use psrc_mobile::{psrc_mobile_call, psrc_mobile_free};
use serde_json::{json, Value};
use std::{
    ffi::{CStr, CString},
    net::UdpSocket,
    time::Duration,
};

#[test]
fn registration_artifact_wakes_with_decoded_text_and_preserves_nonce_key_bytes() {
    for (platform, name, port, encoded, numeric) in [
        (HostPlatform::Ps4, "PS4", 987, "3030303030303031", "1"),
        (
            HostPlatform::Ps5,
            "PS5",
            9302,
            "31323334414243440000000000000000",
            "305441741",
        ),
    ] {
        let header = format!("HTTP/1.1 200 OK\r\n{name}-RegistKey: {encoded}\r\nRP-Key: 000306090c0f1215181b1e2124272a2d\r\n{name}-MAC: aabbccddeeff\r\n\r\n");
        let envelope = parse_response_envelope_from_header_text(&header).unwrap();
        let artifact = parse_lan_response_artifact("console", platform.clone(), &envelope).unwrap();
        // PS4 的 987 属于受限端口，使用动态对端验证共享发送；PS5 验证完整 ABI。
        let server = UdpSocket::bind(("127.0.0.1", if name == "PS5" { port } else { 0 })).unwrap();
        server
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let input = CString::new(json!({"action":"wake", "operationID":format!("wire-wake-{name}"), "address":"127.0.0.1", "platform":name.to_ascii_lowercase(), "key":artifact.rp_regist_key}).to_string()).unwrap();
        if name == "PS5" {
            unsafe {
                let output = psrc_mobile_call(input.as_ptr());
                let result: Value =
                    serde_json::from_slice(CStr::from_ptr(output).to_bytes()).unwrap();
                psrc_mobile_free(output);
                assert_eq!(result, json!({"result":true}));
            }
        } else {
            use psengine_discovery::{
                send_wakeup, DiscoveryProtocol, DiscoveryTarget, WakeupCredential, WakeupRequest,
            };
            send_wakeup(&WakeupRequest {
                target: DiscoveryTarget::new(server.local_addr().unwrap(), DiscoveryProtocol::Ps4),
                credential: WakeupCredential::from_registration_key(&artifact.rp_regist_key)
                    .unwrap(),
            })
            .unwrap();
        }
        let mut bytes = [0; 512];
        let (size, _) = server.recv_from(&mut bytes).unwrap();
        let version = if name == "PS5" {
            "00030010"
        } else {
            "00020020"
        };
        assert_eq!(&bytes[..size], format!("WAKEUP * HTTP/1.1\nclient-type:vr\nauth-type:R\nmodel:w\napp-type:r\nuser-credential:{numeric}\ndevice-discovery-protocol-version:{version}\n\0").as_bytes());
        let request = build_session_request(&SessionRequestBuildInput {
            host: "127.0.0.1".into(),
            port: 9295,
            platform,
            rp_version: if name == "PS5" { "1.0" } else { "10.0" }.into(),
            rp_regist_key: artifact.rp_regist_key.clone(),
        })
        .unwrap();
        assert!(request
            .request_header_text
            .contains(&format!("RP-Registkey: {}\r\n", &encoded[..16])));
        assert_eq!(artifact.rp_regist_key, encoded);
    }
}
