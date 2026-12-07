use crate::{
    AccountId, LanEncryptionPlaceholder, LanPlatformMetadata, LanPrepareCryptoInput,
    LanPreparedRequest, OnlineId, PairingPin, RegistrationCryptoProvider,
    RegistrationProtocolError, RegistrationProtocolProfile, RegistrationRequestDraft,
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

pub(crate) fn platform_metadata(profile: RegistrationProtocolProfile) -> LanPlatformMetadata {
    let prefix = if profile.platform() == app_core::HostPlatform::Ps5 {
        "PS5"
    } else {
        "PS4"
    };
    LanPlatformMetadata {
        client_type: if profile.accepts_online_id() {
            "Windows"
        } else {
            "dabfa2ec873de5839bee8d3f4c0239c4282c07c25c6077a2931afcf0adc0d34f"
        }
        .into(),
        rp_version: profile.rp_version().map(str::to_string),
        regist_key_header: format!("{prefix}-RegistKey"),
        mac_header: format!("{prefix}-Mac"),
        nickname_header: format!("{prefix}-Nickname"),
    }
}

pub(crate) fn validate_draft(
    draft: &RegistrationRequestDraft,
) -> Result<(), RegistrationProtocolError> {
    if draft.host_id.trim().is_empty()
        || draft.host_id.len() > 256
        || draft.host_id.chars().any(char::is_control)
    {
        return Err(invalid("主机记录 ID 需要有效的稳定标识"));
    }
    app_core::HostAddress::parse(&draft.address).map_err(|e| invalid(&e.to_string()))?;
    if draft.platform != draft.profile.platform() {
        return Err(invalid("协议分档与主机平台需要一致"));
    }
    if draft.registration_port == 0 {
        return Err(invalid("注册端口需要非零值"));
    }
    if draft.account_kind == crate::RegistrationAccountKind::OnlineId
        && !draft.profile.accepts_online_id()
    {
        return Err(invalid("当前协议需要 Account ID"));
    }
    if draft.mode != crate::RegistrationMode::LanPin {
        return Err(invalid("当前配对入口支持 LAN PIN 模式"));
    }
    if let Some(local) = &draft.local_address {
        app_core::HostAddress::parse(local).map_err(|e| invalid(&e.to_string()))?;
    }
    if draft.psn_online_id.is_some() && draft.psn_account_id.is_some() {
        return Err(invalid("请提供一种账号标识"));
    }
    if let Some(online) = &draft.psn_online_id {
        if !draft.profile.accepts_online_id() {
            return Err(invalid("当前协议需要 Account ID"));
        }
        OnlineId::parse(online)?;
    }
    if let Some(account) = &draft.psn_account_id {
        AccountId::parse(account)?;
    }
    Ok(())
}

// Prepare 仅形成协议上下文；PIN 和账号齐备后才生成加密请求。
pub(crate) fn build_lan_prepare(
    draft: &RegistrationRequestDraft,
    _plan_id: &str,
) -> Result<LanPreparedRequest, RegistrationProtocolError> {
    validate_draft(draft)?;
    Ok(LanPreparedRequest {
        request_path: draft.profile.request_path().into(),
        request_header: String::new(),
        inner_header: String::new(),
        payload_bytes: Vec::new(),
        encrypted_payload_bytes: Vec::new(),
        platform_metadata: platform_metadata(draft.profile),
        ambassador_hex: String::new(),
        encryption_placeholder: LanEncryptionPlaceholder {
            scheme: "pending-context".into(),
            counter: 0,
            nonce_hex: String::new(),
            tag_hex: String::new(),
            note: "等待真实 PIN 与账号输入".into(),
        },
    })
}

pub(crate) fn build_lan_prepare_with_provider(
    draft: &RegistrationRequestDraft,
    plan_id: &str,
    pin: &PairingPin,
    crypto_provider: &dyn RegistrationCryptoProvider,
) -> Result<LanPreparedRequest, RegistrationProtocolError> {
    let mut prepared = build_lan_prepare(draft, plan_id)?;
    let metadata = &prepared.platform_metadata;
    let inner_header = if let Some(online) = &draft.psn_online_id {
        format!(
            "Client-Type: Windows\r\nNp-Online-Id: {}\r\n",
            OnlineId::parse(online)?.as_str()
        )
    } else {
        let account = AccountId::parse(
            draft
                .psn_account_id
                .as_deref()
                .ok_or_else(|| invalid("需要 Account ID"))?,
        )?;
        format!(
            "Client-Type: {}\r\nNp-AccountId: {}\r\n",
            metadata.client_type,
            account.to_base64()
        )
    };
    let crypto = crypto_provider.encrypt_prepare(&LanPrepareCryptoInput {
        plan_id: plan_id.into(),
        request_path: prepared.request_path.clone(),
        inner_header: inner_header.clone(),
        payload_bytes: inner_header.as_bytes().to_vec(),
        counter: 0,
        profile: draft.profile,
        pin: pin.clone(),
    })?;
    let local = draft.local_address.as_deref().unwrap_or(&draft.address);
    let header = crate::transport::format_registration_header(
        &prepared.request_path,
        local,
        crypto.encrypted_payload_bytes.len(),
        metadata.rp_version.as_deref(),
    );
    prepared.request_header = header;
    prepared.payload_bytes = inner_header.as_bytes().to_vec();
    prepared.inner_header = inner_header;
    prepared.encrypted_payload_bytes = crypto.encrypted_payload_bytes;
    prepared.encryption_placeholder = crypto.metadata;
    Ok(prepared)
}

fn invalid(message: &str) -> RegistrationProtocolError {
    RegistrationProtocolError::InvalidInput(message.into())
}
