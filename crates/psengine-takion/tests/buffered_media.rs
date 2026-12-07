use psengine_stream::{fec, StreamEvent};
use psengine_takion::{launch::VideoCodec, media::*, protocol::*, wire::*, TakionVersion};
use std::time::{Duration, Instant};

fn sample(name: &str) -> Vec<u8> {
    let rows: serde_json::Value = serde_json::from_str(include_str!(
        "../../psengine-stream/tests/vectors/bitstream.json"
    ))
    .unwrap();
    let hex = rows["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == name)
        .unwrap()["data"]
        .as_str()
        .unwrap();
    hex.as_bytes()
        .chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

fn packet(frame: u16, unit: u16, payload: Vec<u8>, received_at: Instant) -> MediaEvent {
    let mut wire = vec![0; 25];
    wire[0] = 2;
    wire[1..3].copy_from_slice(&(frame * 3 + unit).to_be_bytes());
    wire[3..5].copy_from_slice(&frame.to_be_bytes());
    wire[5..9].copy_from_slice(&(((unit as u32) << 21) | (2 << 10) | 1).to_be_bytes());
    wire[9] = 1;
    MediaEvent::Av(AvPacket {
        received_at,
        header: AvHeader::parse(TakionVersion::Ps5, &wire).unwrap(),
        position: 0,
        payload,
    })
}

#[test]
fn old_buffered_fragments_recover_before_idle_tick_and_real_loss_still_expires() {
    let received = Instant::now();
    let delivered = received + Duration::from_millis(50);
    let mut info = StreamInfo::input_audio();
    info.resolutions = vec![Resolution {
        width: 1920,
        height: 1080,
        video_header: sample("h264-sps"),
    }];
    let mut config = PipelineConfig::default();
    config.video.wait = Duration::from_millis(12);
    let mut pipeline = StreamPipeline::new(config, VideoCodec::H264, &info, delivered).unwrap();
    let data = sample("h264-idr");
    let size = data.len().div_ceil(2);
    let sources: Vec<_> = data
        .chunks(size)
        .map(|chunk| {
            let mut shard = ((size - chunk.len()) as u16).to_be_bytes().to_vec();
            shard.extend_from_slice(chunk);
            shard.resize(size + 2, 0);
            shard
        })
        .collect();
    let parity = fec::encode(&sources, 1).unwrap();
    assert!(pipeline
        .ingest(packet(7, 0, sources[0].clone(), received), delivered)
        .unwrap()
        .is_empty());
    let mut output = pipeline
        .ingest(
            packet(7, 2, parity[0].clone(), received + Duration::from_millis(1)),
            delivered,
        )
        .unwrap();
    output.extend(pipeline.tick(delivered));
    assert!(!output.iter().any(|event| matches!(
        event,
        MediaEvent::ProtocolError(_)
            | MediaEvent::Encoded(StreamEvent::VideoLost(_) | StreamEvent::RequestIdr)
    )));
    let video = output
        .iter()
        .find_map(|event| match event {
            MediaEvent::Encoded(StreamEvent::Video(video)) => Some(video),
            _ => None,
        })
        .unwrap();
    assert_eq!(video.data, data);
    assert_eq!(video.first_receive, received);
    assert_eq!(video.last_receive, received + Duration::from_millis(1));
    assert_eq!(video.recovered, 1);
    assert!(video.independent);

    assert!(pipeline
        .ingest(packet(8, 0, sources[0].clone(), delivered), delivered)
        .unwrap()
        .is_empty());
    let expired = pipeline.tick(delivered + Duration::from_millis(13));
    assert!(expired.iter().any(|event| matches!(event,
        MediaEvent::Encoded(StreamEvent::VideoLost(range)) if range.start == 8 && range.end == 8
    )));
    assert!(expired
        .iter()
        .any(|event| matches!(event, MediaEvent::Encoded(StreamEvent::RequestIdr))));
}
