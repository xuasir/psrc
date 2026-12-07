//! 协商收口与原生音频输入契约见 senkusha/audio.md。
use psengine_takion::{launch::*, media::*, microphone::MicrophoneSender, protocol::*};
use serde_json::Value;
use std::time::{Duration, Instant};
fn info(count: usize) -> StreamInfo {
    let mut i = StreamInfo::input_audio();
    i.audio_header[0] = 2;
    i.resolutions = (0..count)
        .map(|_| Resolution {
            width: 1920,
            height: 1080,
            video_header: vec![0, 0, 0, 1, 0x67, 66, 0, 30, 0x96],
        })
        .collect();
    i
}
fn bytes(v: &Value) -> Vec<u8> {
    v.as_str()
        .unwrap()
        .as_bytes()
        .chunks_exact(2)
        .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap())
        .collect()
}

#[test]
fn extension_audio_keeps_channel_identity_and_primary_reorder_is_independent() {
    use psengine_takion::{
        wire::{AvHeader, AvPacket},
        TakionVersion,
    };
    let now = Instant::now();
    let mut info = info(1);
    let mut header = info.audio_header.clone();
    header[2..6].copy_from_slice(&3000u32.to_be_bytes());
    header[6..10].copy_from_slice(&30u32.to_be_bytes());
    info.audio_channels = vec![AudioChannel {
        kind: 3,
        header,
        raw_pcm: Some(true),
    }];
    let mut config = PipelineConfig::default();
    config.audio.prefill = 1;
    let mut pipeline = StreamPipeline::new(config, VideoCodec::H264, &info, now).unwrap();
    let packet = |channel| {
        let mut raw = vec![0; 24];
        raw[0] = 3;
        raw[9] = 5;
        raw[19] = channel;
        raw[5..9].copy_from_slice(&((4u32 << 8) | 1).to_be_bytes());
        let header = AvHeader::parse(TakionVersion::Ps5, &raw).unwrap();
        assert_eq!(header.audio_channel, channel);
        MediaEvent::Av(AvPacket {
            header,
            received_at: now,
            position: 0,
            payload: vec![1, 0, 2, 0],
        })
    };
    let warning = pipeline.ingest(packet(3), now).unwrap();
    assert!(
        matches!(&warning[..], [MediaEvent::AudioChannelPending {kind:3,format:Some(format),raw_pcm:Some(true),..}]
        if format.rate == 3000)
    );
    assert!(pipeline.ingest(packet(3), now).unwrap().is_empty());
    assert!(matches!(&pipeline.ingest(packet(0), now).unwrap()[..],
        [MediaEvent::Encoded(StreamEvent::Audio(unit))] if unit.kind == psengine_stream::AudioKind::Audio));
    assert!(matches!(&pipeline.ingest(packet(2), now).unwrap()[..],
        [MediaEvent::Encoded(StreamEvent::Audio(unit))] if unit.kind == psengine_stream::AudioKind::Haptics));
    pipeline.ingest(MediaEvent::StreamInfo(info), now).unwrap();
    assert_eq!(pipeline.ingest(packet(3), now).unwrap().len(), 1);
}
#[test]
fn initial_and_updated_negotiation_have_same_profile_and_byte_limits() {
    let mut i = info(8);
    assert!(i.validate_media().is_ok());
    assert!(info(9).validate_media().is_err());
    i.resolutions[0].video_header = vec![1; 65536];
    assert!(i.validate_media().is_err());
    i = info(1);
    i.resolutions[0].video_header.clear();
    assert!(i.validate_media().is_err());
    assert!(StreamPipeline::new(Default::default(), VideoCodec::H264, &i, Instant::now()).is_err());
}
#[test]
fn audio_formats_extensions_and_advisory_timeouts_preserve_native_values() {
    let v: Value = serde_json::from_str(include_str!("vectors/audio-contract.json")).unwrap();
    let mut i = info(1);
    i.start_timeout = Some(0);
    i.afk_timeout = Some(1);
    i.disconnect_timeout = Some(u32::MAX);
    i.audio_channels = v["headers"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(index, r)| AudioChannel {
            kind: index as u32 + 900,
            header: bytes(&r["input"]),
            raw_pcm: match index {
                0 => None,
                1 => Some(true),
                _ => Some(false),
            },
        })
        .collect();
    let decoded = Message::decode(&Message::StreamInfo(i.clone()).encode().unwrap()).unwrap();
    assert_eq!(decoded, Message::StreamInfo(i.clone()));
    let audio = i.validate_media().unwrap();
    assert_eq!(audio.primary, AudioFormat::parse(&i.audio_header).unwrap());
    for (index, row) in v["headers"].as_array().unwrap().iter().enumerate() {
        let channel = &audio.channels[index];
        let f = channel.format;
        assert_eq!(channel.kind, 900 + index as u32);
        assert_eq!(channel.raw_pcm, i.audio_channels[index].raw_pcm);
        assert_eq!(
            f.channels as u64,
            row["reference"]["channels"].as_u64().unwrap()
        );
        assert_eq!(f.bits as u64, row["reference"]["bits"].as_u64().unwrap());
        assert_eq!(f.rate as u64, row["reference"]["rate"].as_u64().unwrap());
        assert_eq!(
            f.frame_samples as u64,
            row["reference"]["samples"].as_u64().unwrap()
        );
    }
    let p = StreamPipeline::new(Default::default(), VideoCodec::H264, &i, Instant::now()).unwrap();
    assert_eq!(p.audio_negotiation(), &audio);
}
#[test]
fn rejected_update_keeps_existing_audio_negotiation() {
    let now = Instant::now();
    let i = info(1);
    let mut p = StreamPipeline::new(Default::default(), VideoCodec::H264, &i, now).unwrap();
    let before = p.audio_negotiation().clone();
    let mut bad = info(9);
    bad.audio_header[0] = 4;
    assert!(p.ingest(MediaEvent::StreamInfo(bad), now).is_err());
    assert_eq!(p.audio_negotiation(), &before);
    let mut valid = info(1);
    valid.audio_header[0] = 4;
    assert!(p
        .ingest(
            MediaEvent::StreamInfo(valid),
            now + Duration::from_millis(1)
        )
        .is_ok());
    assert_eq!(p.audio_negotiation().primary.channels, 4);
}
#[test]
fn extension_count_format_and_aggregate_budgets_are_checked_before_update() {
    let mut i = info(8);
    let channel = AudioChannel {
        kind: u32::MAX,
        header: i.audio_header.clone(),
        raw_pcm: None,
    };
    i.audio_channels = vec![channel; 16];
    assert!(i.validate_media().is_ok());
    i.audio_channels.push(i.audio_channels[0].clone());
    assert!(i.validate_media().is_err());
    i.audio_channels.pop();
    i.audio_channels[1].header.pop();
    assert!(i.validate_media().is_err());
    i.audio_channels[1].header = i.audio_header.clone();
    i.resolutions[0].video_header = vec![1; 65500];
    assert!(i.validate_media().is_err());
    i = info(1);
    i.resolutions[0].video_header = vec![1; 65520];
    // 原始头预算以内，完整protobuf连同宽高/字段标签超过64KiB。
    assert!(i.resolutions[0].video_header.len() + i.audio_header.len() < 65536);
    assert!(i.validate_media().is_err());
}
#[test]
fn native_microphone_lengths_skip_without_advancing_history() {
    let v: Value = serde_json::from_str(include_str!("vectors/audio-contract.json")).unwrap();
    for row in v["microphone"].as_array().unwrap() {
        let mut sender = MicrophoneSender::default();
        let size = row["size"].as_u64().unwrap() as usize;
        let mut count = 0;
        for _ in 0..3 {
            if let Some(p) = sender.prepare_encoded(&vec![0x5a; size]) {
                let version = if row["ps5"] == true {
                    psengine_takion::TakionVersion::Ps5
                } else {
                    psengine_takion::TakionVersion::Ps4
                };
                assert_eq!(
                    p.encode(version, 0).unwrap(),
                    bytes(&row["reference"]["output"])
                );
                sender.commit(&p).unwrap();
                count += 1;
            }
        }
        assert_eq!(count, row["reference"]["sends"].as_u64().unwrap());
        assert!(sender.prepare_encoded(&[1; 3]).is_none());
        if size != 40 {
            assert!(sender.prepare([7; 40]).is_none());
            assert!(sender.prepare([8; 40]).is_none());
            let p = sender.prepare([9; 40]).unwrap();
            assert_eq!(p.index, 0);
            assert_eq!(&p.payload[40..80], &[7; 40]);
            assert_eq!(&p.payload[80..], &[8; 40]);
        }
    }
}
#[test]
fn av_markers_preserve_audio_haptics_bytes_and_rejected_update_keeps_pending_units() {
    use psengine_stream::AudioKind;
    use psengine_takion::{
        wire::{AvHeader, AvPacket},
        TakionVersion,
    };
    let now = Instant::now();
    let mut i = info(1);
    i.audio_channels = vec![AudioChannel {
        kind: 900,
        header: i.audio_header.clone(),
        raw_pcm: Some(true),
    }];
    let mut p = StreamPipeline::new(Default::default(), VideoCodec::H264, &i, now).unwrap();
    for marker in [0, 2] {
        let data = vec![marker, 0, 255, 3];
        let mut raw = vec![0; 20];
        raw[0] = 3;
        raw[9] = 5;
        raw[19] = marker;
        raw[5..9].copy_from_slice(&((4u32 << 8) | 1).to_be_bytes());
        raw.extend_from_slice(&data);
        let header = AvHeader::parse(TakionVersion::Ps5, &raw).unwrap();
        assert!(p
            .ingest(
                MediaEvent::Av(AvPacket {
                    header,
                    received_at: now,
                    position: 0,
                    payload: data
                }),
                now
            )
            .unwrap()
            .is_empty());
    }
    assert!(p.ingest(MediaEvent::StreamInfo(info(9)), now).is_err());
    let units = p
        .tick(now + Duration::from_millis(20))
        .into_iter()
        .filter_map(|e| match e {
            MediaEvent::Encoded(StreamEvent::Audio(a)) => Some(a),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(units.len(), 2);
    assert_eq!(
        (units[0].kind, units[1].kind),
        (AudioKind::Audio, AudioKind::Haptics)
    );
    assert_eq!(units[0].data, [0, 0, 255, 3]);
    assert_eq!(units[1].data, [2, 0, 255, 3]);
    assert_eq!(p.audio_negotiation(), &i.validate_media().unwrap());
}
