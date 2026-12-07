//! 真实 DDP / 注册 UDP 对端覆盖移动 ABI 的待机拒绝、网络错误与取消回收。
use psrc_mobile::{psrc_mobile_call, psrc_mobile_cancel, psrc_mobile_free};
use serde_json::{json, Value};
use std::{
    ffi::{CStr, CString},
    net::UdpSocket,
    time::Duration,
};

fn call(operation: &str, port: u16) -> Value {
    let draft = json!({
        "hostId": "mobile-pairing-console", "hostName": "PS5", "address": "127.0.0.1",
        "platform": "ps5", "profile": "ps5V1", "mode": "lanPin",
        "registrationPort": port, "sessionPort": 9295, "accountKind": "accountId",
    });
    let input = CString::new(
        json!({
            "action": "pair", "operationID": operation, "draft": draft.to_string(),
            "pin": "00123456", "account": "AQIDBAUGBwg=",
        })
        .to_string(),
    )
    .unwrap();
    unsafe {
        let output = psrc_mobile_call(input.as_ptr());
        let result = serde_json::from_slice(CStr::from_ptr(output).to_bytes()).unwrap();
        psrc_mobile_free(output);
        result
    }
}

#[test]
fn pairing_reports_standby_and_network_failure_and_cancels_before_registration() {
    // 仅此集成测试占用回环 DDP 端口，注册目标使用系统分配端口。
    let ddp = UdpSocket::bind("127.0.0.1:9302").unwrap();
    ddp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let registration = UdpSocket::bind("127.0.0.1:0").unwrap();
    registration.set_nonblocking(true).unwrap();
    let port = registration.local_addr().unwrap().port();
    let peer = std::thread::spawn(move || {
        let mut bytes = [0u8; 2048];
        for status in ["620 Server Standby", "200 OK", "cancel"] {
            let (n, client) = ddp.recv_from(&mut bytes).unwrap();
            assert!(bytes[..n].starts_with(b"SRCH * HTTP/1.1"));
            if status == "cancel" {
                let operation = CString::new("mobile-pair-cancel").unwrap();
                unsafe { psrc_mobile_cancel(operation.as_ptr()) };
            } else {
                let response = format!("HTTP/1.1 {status}\nhost-id:aabbccddeeff\nhost-request-port:997\ndevice-discovery-protocol-version:00030010\n");
                ddp.send_to(response.as_bytes(), client).unwrap();
            }
        }
    });

    assert_eq!(
        call("mobile-pair-standby", port),
        json!({"error":"pairing_not_ready"})
    );
    assert_eq!(
        registration.recv_from(&mut [0u8; 128]).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    drop(registration);
    assert_eq!(
        call("mobile-pair-network", port),
        json!({"error":"pairing_network"})
    );

    let registration = UdpSocket::bind(("127.0.0.1", port)).unwrap();
    registration.set_nonblocking(true).unwrap();
    assert_eq!(
        call("mobile-pair-cancel", port),
        json!({"error":"cancelled"})
    );
    assert_eq!(
        registration.recv_from(&mut [0u8; 128]).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    peer.join().unwrap();
}
