//! 媒体控制 protobuf，依据 docs/protocol/senkusha.md。
use super::{
    fields::{Encoder, Fields},
    *,
};
use crate::TakionError;
pub(super) fn encode(m: &Message) -> Result<Vec<u8>> {
    if let Message::Unknown { kind, encoded } = m {
        let f = Fields::parse(encoded)?;
        if f.required(1)? != *kind {
            return Err(TakionError::InvalidPacket("未知 protobuf type"));
        }
        return Ok(encoded.clone());
    }
    let mut root = Encoder::default();
    root.uint(1, m.kind());
    let mut p = Encoder::default();
    let field = match m {
        Message::Big(b) => {
            p.uint(1, b.version);
            p.string(2, &b.session);
            p.string(3, &b.launch_spec);
            p.bytes(4, &b.encrypted_key);
            p.opt_bytes(5, b.public_key.as_deref());
            p.opt_bytes(6, b.signature.as_deref());
            Some(2)
        }
        Message::Bang(b) => {
            p.uint(1, b.version);
            p.uint(2, b.token);
            p.boolean(3, b.key_accepted);
            p.boolean(4, b.version_accepted);
            p.string(5, &b.session);
            if let Some(e) = &b.extended {
                p.bytes(6, &event_encode(e)?);
            }
            p.opt_string(7, b.version_text.as_deref());
            p.opt_bytes(8, b.public_key.as_deref());
            p.opt_bytes(9, b.signature.as_deref());
            Some(3)
        }
        Message::CorruptFrame { start, end } => {
            p.uint(1, *start);
            p.uint(2, *end);
            Some(6)
        }
        Message::Disconnect { reason, extended } => {
            p.string(1, reason);
            if let Some(e) = extended {
                p.bytes(2, &event_encode(e)?);
            }
            Some(10)
        }
        Message::Senkusha(command) => {
            p = super::probe::encode(command)?;
            Some(14)
        }
        Message::StreamInfo(s) => {
            if s.resolutions.len() > 16 || s.audio_channels.len() > 16 {
                return Err(TakionError::InvalidPacket("StreamInfo 重复元素上限"));
            }
            for r in &s.resolutions {
                let mut b = Encoder::default();
                b.uint(1, r.width);
                b.uint(2, r.height);
                b.bytes(3, &r.video_header);
                p.bytes(1, &b.finish()?);
            }
            p.bytes(2, &s.audio_header);
            p.opt_uint(3, s.start_timeout);
            p.opt_uint(4, s.afk_timeout);
            p.opt_uint(5, s.disconnect_timeout);
            p.opt_uint(6, s.congestion_interval);
            for c in &s.audio_channels {
                let mut b = Encoder::default();
                b.uint(1, c.kind);
                b.bytes(2, &c.header);
                b.opt_bool(3, c.raw_pcm);
                p.bytes(7, &b.finish()?);
            }
            Some(15)
        }
        Message::Controller(c) => {
            if let Some(id) = c.id {
                p.signed(1, id);
            }
            p.opt_bool(2, c.connected);
            p.opt_uint(3, c.kind);
            Some(22)
        }
        Message::Microphone(c) => {
            p.signed(1, c.id);
            p.boolean(2, c.connected);
            p.opt_bool(3, c.result);
            Some(30)
        }
        Message::ProtocolRequest(versions) => {
            if versions.len() > 32 {
                return Err(TakionError::InvalidPacket("版本数量"));
            }
            for v in versions {
                p.uint(1, *v);
            }
            Some(31)
        }
        Message::ProtocolAck(version) => {
            p.opt_uint(1, *version);
            Some(32)
        }
        _ => None,
    };
    if let Some(n) = field {
        root.bytes(n, &p.finish()?);
    }
    root.finish()
}
pub(super) fn decode(b: &[u8]) -> Result<Message> {
    let f = Fields::parse(b)?;
    let kind = f.required(1)?;
    let field = match kind {
        0 => 2,
        1 => 3,
        5 => 6,
        8 => 10,
        12 => 14,
        13 => 15,
        21 => 22,
        30 => 30,
        31 => 31,
        32 => 32,
        _ => 0,
    };
    let p = if field == 0 {
        None
    } else {
        Some(Fields::parse(f.required_bytes(field)?)?)
    };
    let p = p.as_ref();
    Ok(match kind {
        0 => {
            let p = p.unwrap();
            Message::Big(Big {
                version: p.required(1)?,
                session: p.required_string(2)?,
                launch_spec: p.required_string(3)?,
                encrypted_key: p.required_bytes(4)?.to_vec(),
                public_key: p.bytes(5)?.map(Vec::from),
                signature: p.bytes(6)?.map(Vec::from),
            })
        }
        1 => {
            let p = p.unwrap();
            Message::Bang(Bang {
                version: p.required(1)?,
                token: p.required(2)?,
                key_accepted: p.required_bool(3)?,
                version_accepted: p.required_bool(4)?,
                session: p.required_string(5)?,
                extended: p.bytes(6)?.map(event_decode).transpose()?,
                version_text: p.string(7)?,
                public_key: p.bytes(8)?.map(Vec::from),
                signature: p.bytes(9)?.map(Vec::from),
            })
        }
        3 => Message::Heartbeat,
        5 => {
            let p = p.unwrap();
            Message::CorruptFrame {
                start: p.required(1)?,
                end: p.required(2)?,
            }
        }
        8 => {
            let p = p.unwrap();
            Message::Disconnect {
                reason: p.required_string(1)?,
                extended: p.bytes(2)?.map(event_decode).transpose()?,
            }
        }
        12 => Message::Senkusha(super::probe::decode(p.unwrap())?),
        13 => {
            let p = p.unwrap();
            Message::StreamInfo(StreamInfo {
                resolutions: p
                    .repeated(1, 16)?
                    .into_iter()
                    .map(|b| {
                        let p = Fields::parse(b)?;
                        Ok(Resolution {
                            width: p.required(1)?,
                            height: p.required(2)?,
                            video_header: p.required_bytes(3)?.to_vec(),
                        })
                    })
                    .collect::<Result<_>>()?,
                audio_header: p.required_bytes(2)?.to_vec(),
                start_timeout: p.uint(3)?,
                afk_timeout: p.uint(4)?,
                disconnect_timeout: p.uint(5)?,
                congestion_interval: p.uint(6)?,
                audio_channels: p
                    .repeated(7, 16)?
                    .into_iter()
                    .map(|b| {
                        let p = Fields::parse(b)?;
                        Ok(AudioChannel {
                            kind: p.required(1)?,
                            header: p.required_bytes(2)?.to_vec(),
                            raw_pcm: p.boolean(3)?,
                        })
                    })
                    .collect::<Result<_>>()?,
            })
        }
        14 => Message::StreamInfoAck,
        21 => {
            let p = p.unwrap();
            Message::Controller(ControllerConnection {
                id: p.signed(1)?,
                connected: p.boolean(2)?,
                kind: p.uint(3)?,
            })
        }
        25 => Message::IdrRequest,
        30 => {
            let p = p.unwrap();
            Message::Microphone(MicrophoneConnection {
                id: p
                    .signed(1)?
                    .ok_or(TakionError::InvalidPacket("microphone id"))?,
                connected: p.required_bool(2)?,
                result: p.boolean(3)?,
            })
        }
        31 => Message::ProtocolRequest(p.unwrap().integers(1, 32)?),
        32 => Message::ProtocolAck(p.unwrap().uint(1)?),
        _ => Message::Unknown {
            kind,
            encoded: b.to_vec(),
        },
    })
}
fn event_encode(e: &EventCode) -> Result<Vec<u8>> {
    let mut p = Encoder::default();
    p.string(1, &e.code);
    p.opt_string(2, e.name.as_deref());
    p.opt_string(3, e.description.as_deref());
    p.finish()
}
fn event_decode(b: &[u8]) -> Result<EventCode> {
    let p = Fields::parse(b)?;
    Ok(EventCode {
        code: p.required_string(1)?,
        name: p.string(2)?,
        description: p.string(3)?,
    })
}
