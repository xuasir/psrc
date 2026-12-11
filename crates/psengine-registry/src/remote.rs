//! PSN会话内注册与原RUDP socket交回；独立实现依据 docs/protocol/registration.md。
use crate::*;
use app_core::{CancellationToken, HostRegistrationTarget};
use psengine_crypto::{RegistrationCipher, RemoteRegistrationSecrets};
use psengine_remote::{
    rudp::{Config, Connection, HandshakeSeed, RudpStream},
    signaling::RemoteRegistrationData,
    RemoteError,
};
use std::{net::UdpSocket, time::Instant};
use zeroize::Zeroizing;
pub struct RemoteRegistrationRequest {
    pub host_id: String,
    pub profile: RegistrationProtocolProfile,
    pub account_id: AccountId,
    pub data: RemoteRegistrationData,
}
impl std::fmt::Debug for RemoteRegistrationRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RemoteRegistrationRequest([REDACTED])")
    }
}
pub struct RemoteRegistrationResult {
    pub socket: UdpSocket,
    pub next_handshake: HandshakeSeed,
    pub artifact: RegistrationArtifact,
}
pub fn register(
    socket: UdpSocket,
    request: RemoteRegistrationRequest,
    config: Config,
    deadline: Instant,
    token: &CancellationToken,
) -> Result<RemoteRegistrationResult, RegistrationProtocolError> {
    if request.host_id.is_empty()
        || request.host_id.len() > 256
        || request.host_id.chars().any(char::is_control)
    {
        return Err(RegistrationProtocolError::InvalidInput(
            "远程主机记录ID".into(),
        ));
    }
    if !matches!(
        request.profile,
        RegistrationProtocolProfile::Ps4V10 | RegistrationProtocolProfile::Ps5V1
    ) {
        return Err(RegistrationProtocolError::InvalidInput(
            "远程自动注册使用PS4 V10/PS5 V1".into(),
        ));
    }
    check(deadline, token)?;
    let secrets = RemoteRegistrationSecrets {
        data1: request.data.data1.clone(),
        data2: request.data.data2.clone(),
        custom: request.data.custom.clone(),
    };
    let cipher =
        RegistrationCipher::random_remote(crate::crypto::cipher_family(request.profile), &secrets)
            .map_err(|_| RegistrationProtocolError::Unavailable)?;
    let metadata = crate::prepare::platform_metadata(request.profile);
    let inner = Zeroizing::new(format!(
        "Client-Type: {}\r\nNp-AccountId: {}\r\n",
        metadata.client_type,
        request.account_id.to_base64()
    ));
    let payload = Zeroizing::new(cipher.request_payload(inner.as_bytes()));
    let header = crate::transport::format_registration_header(
        request.profile.request_path(),
        &socket.local_addr().map_err(network)?.ip().to_string(),
        payload.len(),
        metadata.rp_version.as_deref(),
    );
    let mut connection = Connection::new(socket, config).map_err(remote_error)?;
    connection
        .handshake(
            HandshakeSeed::random().map_err(remote_error)?,
            deadline,
            token,
        )
        .map_err(remote_error)?;
    let mut stream = RudpStream::new(connection, token.clone()).map_err(remote_error)?;
    // PSN 注册的首个 SESSION 同时承载 HTTP 头和加密正文。
    let mut packet = Zeroizing::new(Vec::with_capacity(header.len() + payload.len()));
    packet.extend_from_slice(header.as_bytes());
    packet.extend_from_slice(&payload);
    let mut offset = 0;
    while offset < packet.len() {
        check(deadline, token)?;
        offset += stream
            .write_until(&packet[offset..], deadline)
            .map_err(remote_error)?;
    }
    let response = crate::transport::read_response(&mut stream, deadline, token)?;
    if response.status_code != 200 {
        return Err(RegistrationProtocolError::TransportRejected {
            status_code: response.status_code,
            application_reason: response
                .response_headers
                .iter()
                .find(|h| h.key.eq_ignore_ascii_case("RP-Application-Reason"))
                .map(|h| h.value.clone()),
            message: "远程自动注册被主机拒绝".into(),
        });
    }
    stream.finish_http(deadline).map_err(remote_error)?;
    let plaintext = cipher.decrypt(0, &response.encrypted_response_payload_bytes);
    let text = std::str::from_utf8(&plaintext)
        .map_err(|_| RegistrationProtocolError::InvalidInput("远程注册解密正文".into()))?;
    let wrapped = Zeroizing::new(if text.starts_with("HTTP/") {
        text.to_string()
    } else {
        format!("HTTP/1.1 200 OK\r\n{text}")
    });
    let envelope = parse_response_envelope_from_header_text(&wrapped)?;
    let mut artifact =
        parse_lan_response_artifact(&request.host_id, request.profile.platform(), &envelope)?;
    artifact.target = Some(HostRegistrationTarget {
        profile: request.profile,
        registration_port: 9295,
        session_port: 9295,
        psn_account_id: Some(request.account_id.to_base64()),
    });
    check(deadline, token)?;
    let (socket, next_handshake) = stream.into_next_handshake().map_err(remote_error)?;
    Ok(RemoteRegistrationResult {
        socket,
        next_handshake,
        artifact,
    })
}
fn check(deadline: Instant, token: &CancellationToken) -> Result<(), RegistrationProtocolError> {
    if token.is_cancelled() {
        Err(RegistrationProtocolError::Cancelled)
    } else if Instant::now() >= deadline {
        Err(RegistrationProtocolError::Timeout)
    } else {
        Ok(())
    }
}
fn network(error: std::io::Error) -> RegistrationProtocolError {
    RegistrationProtocolError::Network(error.to_string())
}
fn remote_error(error: RemoteError) -> RegistrationProtocolError {
    match error {
        RemoteError::Cancelled => RegistrationProtocolError::Cancelled,
        RemoteError::Timeout(_) => RegistrationProtocolError::Timeout,
        error => RegistrationProtocolError::Network(error.to_string()),
    }
}
