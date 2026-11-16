use crate::{
    has_text, LanPlatformMetadata, LanPrepareCryptoInput, LanPreparedRequest,
    PlaceholderRegistrationCryptoProvider, RegistrationCryptoProvider, RegistrationProtocolError,
    RegistrationRequestDraft,
};

pub(crate) fn pseudo_hex(seed: &str, byte_len: usize) -> String {
    let mut output = String::with_capacity(byte_len * 2);
    for byte in seed.as_bytes() {
        output.push_str(&format!("{:02x}", byte));
        if output.len() >= byte_len * 2 {
            break;
        }
    }
    while output.len() < byte_len * 2 {
        output.push_str("ab");
    }
    output.truncate(byte_len * 2);
    output
}

fn request_path_for_platform(platform: app_core::HostPlatform) -> &'static str {
    match platform {
        app_core::HostPlatform::Ps5 => "/sie/ps5/rp/sess/rgst",
        app_core::HostPlatform::Ps4 => "/sie/ps4/rp/sess/rgst",
        app_core::HostPlatform::Unknown => "/sce/rp/regist",
    }
}

pub(crate) fn platform_metadata(platform: app_core::HostPlatform) -> LanPlatformMetadata {
    match platform {
        app_core::HostPlatform::Ps5 => LanPlatformMetadata {
            client_type: "dabfa2ec873de5839bee8d3f4c0239c4282c07c25c6077a2931afcf0adc0d34f"
                .to_string(),
            rp_version: Some("10.0".to_string()),
            regist_key_header: "PS5-RegistKey".to_string(),
            mac_header: "PS5-Mac".to_string(),
            nickname_header: "PS5-Nickname".to_string(),
        },
        app_core::HostPlatform::Ps4 => LanPlatformMetadata {
            client_type: "dabfa2ec873de5839bee8d3f4c0239c4282c07c25c6077a2931afcf0adc0d34f"
                .to_string(),
            rp_version: Some("9.0".to_string()),
            regist_key_header: "PS4-RegistKey".to_string(),
            mac_header: "PS4-Mac".to_string(),
            nickname_header: "PS4-Nickname".to_string(),
        },
        app_core::HostPlatform::Unknown => LanPlatformMetadata {
            client_type: "Windows".to_string(),
            rp_version: None,
            regist_key_header: "PS4-RegistKey".to_string(),
            mac_header: "PS4-Mac".to_string(),
            nickname_header: "PS4-Nickname".to_string(),
        },
    }
}

pub(crate) fn build_lan_prepare_with_provider(
    draft: &RegistrationRequestDraft,
    plan_id: &str,
    crypto_provider: &dyn RegistrationCryptoProvider,
) -> Result<LanPreparedRequest, RegistrationProtocolError> {
    let path = request_path_for_platform(draft.platform.clone()).to_string();
    let metadata = platform_metadata(draft.platform.clone());
    let local_address = draft
        .local_address
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("10.0.2.15");
    let inner_header = if has_text(&draft.psn_online_id) {
        format!(
            "Client-Type: Windows\r\nNp-Online-Id: {}\r\n",
            draft.psn_online_id.as_deref().unwrap_or_default().trim()
        )
    } else {
        let account_id = draft
            .psn_account_id
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or("AAAAAAAAAAA=");
        format!(
            "Client-Type: {}\r\nNp-AccountId: {}\r\n",
            metadata.client_type, account_id
        )
    };
    let mut request_header = format!(
        "POST {} HTTP/1.1\r\n HTTP/1.1\r\nHOST: {}\r\nUser-Agent: remoteplay Windows\r\nConnection: close\r\nContent-Length: {}\r\n",
        path,
        local_address,
        inner_header.len()
    );
    if let Some(version) = &metadata.rp_version {
        request_header.push_str(&format!("RP-Version: {}\r\n", version));
    }
    request_header.push_str("\r\n");
    let payload = inner_header.as_bytes().to_vec();
    let crypto = crypto_provider.encrypt_prepare(&LanPrepareCryptoInput {
        plan_id: plan_id.to_string(),
        request_path: path.clone(),
        inner_header: inner_header.clone(),
        payload_bytes: payload.clone(),
        counter: 1,
    })?;
    let ambassador_hex = format!("amb-{}", plan_id);
    Ok(LanPreparedRequest {
        request_path: path,
        request_header,
        inner_header,
        payload_bytes: payload,
        encrypted_payload_bytes: crypto.encrypted_payload_bytes,
        platform_metadata: metadata,
        ambassador_hex,
        encryption_placeholder: crypto.metadata,
    })
}

pub(crate) fn build_lan_prepare(
    draft: &RegistrationRequestDraft,
    plan_id: &str,
) -> Result<LanPreparedRequest, RegistrationProtocolError> {
    build_lan_prepare_with_provider(draft, plan_id, &PlaceholderRegistrationCryptoProvider)
}
