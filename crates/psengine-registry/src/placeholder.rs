//! 现有预览注册实现，正式配对协议按独立规格替换。

use crate::*;

#[derive(Debug, Clone, Default)]
pub struct PlaceholderRegistrationCryptoProvider;
#[derive(Debug, Clone, Default)]
pub struct DefaultSimulatedRegistrationTransport;

const FRAME_MAGIC: [u8; 4] = *b"PSEG";
const FRAME_VERSION: u8 = 1;
const FRAME_NONCE_LEN: usize = 12;
const FRAME_TAG_LEN: usize = 16;

fn encode_hex(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push_str(&format!("{:02x}", byte));
    }
    output
}

fn fnv1a64(parts: &[&[u8]]) -> u64 {
    let mut state = 0xcbf29ce484222325u64;
    for part in parts {
        for byte in *part {
            state ^= *byte as u64;
            state = state.wrapping_mul(0x100000001b3);
        }
    }
    state
}

fn xorshift64(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

fn derive_protocol_seed(plan_id: &str, request_path: &str, counter: u64) -> u64 {
    let mut seed = fnv1a64(&[
        plan_id.as_bytes(),
        request_path.as_bytes(),
        &counter.to_be_bytes(),
    ]);
    seed ^= 0x9e3779b97f4a7c15u64;
    seed.rotate_left((counter as u32 & 31) + 1)
}

fn derive_nonce(seed: u64, payload_len: usize) -> [u8; FRAME_NONCE_LEN] {
    let mut state = seed ^ ((payload_len as u64) << 17) ^ 0xa0761d6478bd642fu64;
    let mut nonce = [0u8; FRAME_NONCE_LEN];
    for chunk in nonce.chunks_mut(4) {
        let value = xorshift64(&mut state).to_le_bytes();
        chunk.copy_from_slice(&value[..chunk.len()]);
    }
    nonce
}

fn compute_tag(
    key_seed: u64,
    counter: u64,
    nonce: &[u8],
    ciphertext: &[u8],
) -> [u8; FRAME_TAG_LEN] {
    let mut state_a = key_seed ^ 0x243f6a8885a308d3u64 ^ counter;
    let mut state_b = key_seed.rotate_left(19) ^ 0x13198a2e03707344u64 ^ (ciphertext.len() as u64);
    for (idx, byte) in nonce.iter().chain(ciphertext.iter()).enumerate() {
        let mix = (*byte as u64).wrapping_add((idx as u64).wrapping_mul(0x9e3779b97f4a7c15u64));
        state_a = state_a.rotate_left(7) ^ mix;
        state_a = state_a.wrapping_mul(0xff51afd7ed558ccdu64);
        state_b = state_b.rotate_right(3) ^ state_a.wrapping_add(mix);
        state_b = state_b.wrapping_mul(0xc4ceb9fe1a85ec53u64);
    }

    let mut tag = [0u8; FRAME_TAG_LEN];
    tag[..8].copy_from_slice(&state_a.to_be_bytes());
    tag[8..].copy_from_slice(&state_b.to_be_bytes());
    tag
}

fn tag_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (l, r) in left.iter().zip(right.iter()) {
        diff |= l ^ r;
    }
    diff == 0
}

fn seal_protocol_payload(
    plan_id: &str,
    request_path: &str,
    counter: u64,
    payload_bytes: &[u8],
) -> Result<LanPrepareCryptoOutput, RegistrationProtocolError> {
    if payload_bytes.is_empty() {
        return Err(RegistrationProtocolError::InvalidInput(
            "payload bytes are required for registration encryption".to_string(),
        ));
    }

    let key_seed = derive_protocol_seed(plan_id, request_path, counter);
    let nonce = derive_nonce(key_seed, payload_bytes.len());
    let mut keystream_state = key_seed
        ^ fnv1a64(&[
            &nonce,
            &counter.to_be_bytes(),
            &(payload_bytes.len() as u64).to_be_bytes(),
        ]);
    let mut ciphertext = Vec::with_capacity(payload_bytes.len());
    for byte in payload_bytes {
        let key_byte = (xorshift64(&mut keystream_state) & 0xff) as u8;
        ciphertext.push(*byte ^ key_byte);
    }
    let tag = compute_tag(key_seed, counter, &nonce, &ciphertext);

    let mut frame =
        Vec::with_capacity(4 + 1 + 8 + 1 + nonce.len() + 4 + ciphertext.len() + 1 + tag.len());
    frame.extend_from_slice(&FRAME_MAGIC);
    frame.push(FRAME_VERSION);
    frame.extend_from_slice(&counter.to_be_bytes());
    frame.push(FRAME_NONCE_LEN as u8);
    frame.extend_from_slice(&nonce);
    frame.extend_from_slice(&(ciphertext.len() as u32).to_be_bytes());
    frame.extend_from_slice(&ciphertext);
    frame.push(FRAME_TAG_LEN as u8);
    frame.extend_from_slice(&tag);

    Ok(LanPrepareCryptoOutput {
        encrypted_payload_bytes: frame,
        metadata: LanEncryptionPlaceholder {
            scheme: "psengine-reg-frame-v1".to_string(),
            counter,
            nonce_hex: encode_hex(&nonce),
            tag_hex: encode_hex(&tag),
            note: "frame sealed".to_string(),
        },
    })
}

fn open_protocol_payload(
    input: &LanFinalizeCryptoInput,
) -> Result<LanFinalizeCryptoOutput, RegistrationProtocolError> {
    let frame = &input.encrypted_payload_bytes;
    if frame.len() < 4 + 1 + 8 + 1 + 4 + 1 {
        return Err(RegistrationProtocolError::InvalidInput(
            "registration crypto frame is truncated".to_string(),
        ));
    }
    let mut cursor = 0usize;
    if frame.get(cursor..cursor + 4) != Some(&FRAME_MAGIC) {
        return Err(RegistrationProtocolError::InvalidInput(
            "invalid registration crypto frame magic".to_string(),
        ));
    }
    cursor += 4;

    let version = frame[cursor];
    cursor += 1;
    if version != FRAME_VERSION {
        return Err(RegistrationProtocolError::InvalidInput(
            "unsupported registration crypto frame version".to_string(),
        ));
    }

    let counter_slice = frame.get(cursor..cursor + 8).ok_or_else(|| {
        RegistrationProtocolError::InvalidInput(
            "registration crypto frame counter is truncated".to_string(),
        )
    })?;
    let mut counter_buf = [0u8; 8];
    counter_buf.copy_from_slice(counter_slice);
    let counter = u64::from_be_bytes(counter_buf);
    cursor += 8;
    if input.expected_counter != 0 && counter != input.expected_counter {
        return Err(RegistrationProtocolError::InvalidInput(
            "registration crypto frame counter mismatch".to_string(),
        ));
    }

    let nonce_len = *frame.get(cursor).ok_or_else(|| {
        RegistrationProtocolError::InvalidInput(
            "registration crypto frame nonce length is missing".to_string(),
        )
    })? as usize;
    cursor += 1;
    if nonce_len != FRAME_NONCE_LEN {
        return Err(RegistrationProtocolError::InvalidInput(
            "registration crypto frame nonce length is invalid".to_string(),
        ));
    }
    let nonce = frame.get(cursor..cursor + nonce_len).ok_or_else(|| {
        RegistrationProtocolError::InvalidInput(
            "registration crypto frame nonce is truncated".to_string(),
        )
    })?;
    cursor += nonce_len;

    let ciphertext_len_slice = frame.get(cursor..cursor + 4).ok_or_else(|| {
        RegistrationProtocolError::InvalidInput(
            "registration crypto frame payload length is truncated".to_string(),
        )
    })?;
    let mut ciphertext_len_buf = [0u8; 4];
    ciphertext_len_buf.copy_from_slice(ciphertext_len_slice);
    let ciphertext_len = u32::from_be_bytes(ciphertext_len_buf) as usize;
    cursor += 4;
    let ciphertext = frame.get(cursor..cursor + ciphertext_len).ok_or_else(|| {
        RegistrationProtocolError::InvalidInput(
            "registration crypto frame ciphertext is truncated".to_string(),
        )
    })?;
    cursor += ciphertext_len;

    let tag_len = *frame.get(cursor).ok_or_else(|| {
        RegistrationProtocolError::InvalidInput(
            "registration crypto frame tag length is missing".to_string(),
        )
    })? as usize;
    cursor += 1;
    if tag_len != FRAME_TAG_LEN {
        return Err(RegistrationProtocolError::InvalidInput(
            "registration crypto frame tag length is invalid".to_string(),
        ));
    }
    let tag = frame.get(cursor..cursor + tag_len).ok_or_else(|| {
        RegistrationProtocolError::InvalidInput(
            "registration crypto frame tag is truncated".to_string(),
        )
    })?;
    cursor += tag_len;
    if cursor != frame.len() {
        return Err(RegistrationProtocolError::InvalidInput(
            "registration crypto frame has trailing bytes".to_string(),
        ));
    }

    let key_seed = derive_protocol_seed(&input.plan_id, &input.request_path, counter);
    let expected_tag = compute_tag(key_seed, counter, nonce, ciphertext);
    if !tag_eq(tag, &expected_tag) {
        return Err(RegistrationProtocolError::InvalidInput(
            "registration crypto frame tag mismatch".to_string(),
        ));
    }

    let mut keystream_state = key_seed
        ^ fnv1a64(&[
            nonce,
            &counter.to_be_bytes(),
            &(ciphertext.len() as u64).to_be_bytes(),
        ]);
    let mut plaintext = Vec::with_capacity(ciphertext.len());
    for byte in ciphertext {
        let key_byte = (xorshift64(&mut keystream_state) & 0xff) as u8;
        plaintext.push(*byte ^ key_byte);
    }

    Ok(LanFinalizeCryptoOutput {
        decrypted_payload_bytes: plaintext,
        metadata: LanEncryptionPlaceholder {
            scheme: "psengine-reg-frame-v1".to_string(),
            counter,
            nonce_hex: encode_hex(nonce),
            tag_hex: encode_hex(tag),
            note: "frame opened".to_string(),
        },
    })
}

pub(crate) fn seal_lan_payload_frame(
    plan_id: &str,
    request_path: &str,
    counter: u64,
    payload_bytes: &[u8],
) -> Result<LanPrepareCryptoOutput, RegistrationProtocolError> {
    seal_protocol_payload(plan_id, request_path, counter, payload_bytes)
}

impl RegistrationTransport for DefaultSimulatedRegistrationTransport {
    fn exchange(
        &self,
        request: &RegistrationTransportRequest,
    ) -> Result<RegistrationTransportResponse, RegistrationProtocolError> {
        if request.host_address.trim().is_empty() {
            return Err(RegistrationProtocolError::InvalidInput(
                "host address is required for registration transport exchange".to_string(),
            ));
        }
        if request.encrypted_request_payload_bytes.is_empty() {
            return Err(RegistrationProtocolError::InvalidInput(
                "encrypted request payload is required for registration transport exchange"
                    .to_string(),
            ));
        }

        let response_counter = 2;
        let plaintext_header = format!(
            "HTTP/1.1 200 OK\r\n{}: {}\r\nRP-KeyType: 5\r\nRP-Key: {}\r\n{}: {}\r\n{}: Demo Console\r\n\r\n",
            request.platform_metadata.regist_key_header,
            pseudo_hex(&request.plan_id, 16),
            pseudo_hex(&format!("rp-{}", request.plan_id), 16),
            request.platform_metadata.mac_header,
            pseudo_hex(&format!("mac-{}", request.plan_id), 6),
            request.platform_metadata.nickname_header,
        );
        let sealed = seal_lan_payload_frame(
            &request.plan_id,
            &request.request_path,
            response_counter,
            plaintext_header.as_bytes(),
        )?;
        Ok(RegistrationTransportResponse {
            status_code: 200,
            response_headers: Vec::new(),
            encrypted_response_payload_bytes: sealed.encrypted_payload_bytes,
            response_counter,
        })
    }
}

impl RegistrationCryptoProvider for PlaceholderRegistrationCryptoProvider {
    fn encrypt_prepare(
        &self,
        input: &LanPrepareCryptoInput,
    ) -> Result<LanPrepareCryptoOutput, RegistrationProtocolError> {
        if input.inner_header.trim().is_empty() {
            return Err(RegistrationProtocolError::InvalidInput(
                "inner header is required for registration encryption".to_string(),
            ));
        }
        seal_protocol_payload(
            &input.plan_id,
            &input.request_path,
            input.counter,
            &input.payload_bytes,
        )
    }

    fn decrypt_finalize(
        &self,
        input: &LanFinalizeCryptoInput,
    ) -> Result<LanFinalizeCryptoOutput, RegistrationProtocolError> {
        open_protocol_payload(input)
    }
}
