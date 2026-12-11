//! 移动与桌面共用正式媒体事件到平台租约的转换，保留参考恢复与 PLC 语义。
use crate::{audio::AudioDecoder, packets::*};
use psengine_stream::{AudioKind, Codec, StreamEvent};
use psengine_takion::{media::MediaEvent, protocol::StreamInfo};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MediaMode {
    #[default]
    AudioAndVideo,
    AudioOnly,
    VideoOnly,
}
#[derive(Clone, Copy, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaCounters {
    pub video_bytes: u64,
    pub video_frames: u64,
    pub received: u64,
    pub lost: u64,
    pub recovered: u64,
    pub lost_frames: u64,
    pub idr_requests: u64,
    pub assembly_failures: u64,
    pub reference_failures: u64,
    pub bitstream_failures: u64,
}
pub fn codec_name(codec: Codec) -> &'static str {
    match codec {
        Codec::H264 => "h264",
        Codec::Hevc => "hevc",
        Codec::HevcHdr => "hevcHdr",
    }
}
pub struct MediaPacketizer {
    codec: Codec,
    fps: u32,
    mode: MediaMode,
    info: Option<StreamInfo>,
    audio: AudioDecoder,
    pub counters: MediaCounters,
}
impl MediaPacketizer {
    pub fn new(codec: Codec, fps: u32, mode: MediaMode) -> Self {
        Self {
            codec,
            fps,
            mode,
            info: None,
            audio: AudioDecoder::default(),
            counters: MediaCounters::default(),
        }
    }
    pub fn reset(&mut self) {
        self.info = None;
        self.audio = AudioDecoder::default();
    }
    pub fn configure(&mut self, info: &StreamInfo, generation: u64) -> Result<Vec<Packet>, String> {
        if self.info.as_ref() == Some(info) {
            return Ok(Vec::new());
        }
        let format = info.validate_media().map_err(|e| e.to_string())?;
        if self.mode != MediaMode::VideoOnly {
            self.audio.configure(info)?;
        }
        let primary = format.primary;
        let mut packets = vec![Packet::new(
            AUDIO_CONFIG,
            generation,
            json!({"channels":primary.channels,"bits":primary.bits,"rate":primary.rate,"frameSamples":primary.frame_samples,"layout":primary.layout,"rawPCM":format.channels.iter().any(|c| c.kind == 0 && c.raw_pcm == Some(true))}),
            Vec::new(),
        )];
        for (profile, resolution) in info.resolutions.iter().enumerate() {
            packets.push(Packet::new(VIDEO_CONFIG, generation, json!({"profile":profile,"width":resolution.width,"height":resolution.height,"codec":codec_name(self.codec),"fps":self.fps}), resolution.video_header.clone()));
        }
        self.info = Some(info.clone());
        Ok(packets)
    }
    pub fn consume(&mut self, event: MediaEvent, generation: u64) -> Result<Vec<Packet>, String> {
        let packet = match event {
            MediaEvent::StreamInfo(info) => return self.configure(&info, generation),
            MediaEvent::Device(feedback) => Some(Packet::new(CONTROLLER, generation, json!({"feedback": feedback}), Vec::new())),
            MediaEvent::Encoded(StreamEvent::Audio(audio)) if audio.kind == AudioKind::Haptics => Some(Packet::new(HAPTICS, generation, json!({"frame":audio.frame,"rate":3000,"channels":2,"bits":16}), audio.data)),
            MediaEvent::Encoded(StreamEvent::VideoConfig(config)) => Some(Packet::new(
                VIDEO_CONFIG,
                generation,
                json!({"profile":config.profile,"width":config.width,"height":config.height,"codec":codec_name(config.codec),"fps":self.fps}),
                config.header,
            )),
            MediaEvent::Encoded(StreamEvent::Video(video)) if self.mode != MediaMode::AudioOnly => {
                self.counters.video_bytes += video.data.len() as u64;
                self.counters.video_frames += 1;
                Some(Packet::new(
                    VIDEO,
                    generation,
                    json!({"frame":video.frame,"profile":video.profile,"codec":codec_name(video.codec),"firstReceiveNs":nanos(video.first_receive),"lastReceiveNs":nanos(video.last_receive),"independent":video.independent,"references":video.references,"repaired":video.repaired,"recovered":video.recovered}),
                    video.data,
                ))
            }
            MediaEvent::Encoded(StreamEvent::Audio(audio))
                if audio.kind == AudioKind::Audio && self.mode != MediaMode::VideoOnly =>
            {
                let frame = audio.frame;
                return match self.audio.decode(audio, generation) {
                    Ok(packet) => Ok(packet.into_iter().collect()),
                    Err(error) => Ok(vec![
                        Packet::new(
                            EVENT,
                            generation,
                            json!({"event":"audioDecodeWarning","message":error}),
                            Vec::new(),
                        ),
                        self.audio.conceal(frame, generation)?,
                    ]),
                };
            }
            MediaEvent::Encoded(StreamEvent::AudioLost {
                kind: AudioKind::Audio,
                range,
            }) if self.mode != MediaMode::VideoOnly => {
                return (0..(range.end.wrapping_sub(range.start) as usize + 1).min(8))
                    .map(|step| {
                        self.audio
                            .conceal(range.start.wrapping_add(step as u16), generation)
                    })
                    .collect();
            }
            MediaEvent::Encoded(StreamEvent::VideoLost(range)) => {
                self.counters.lost_frames += range.end.wrapping_sub(range.start) as u64 + 1;
                Some(Packet::new(
                    EVENT,
                    generation,
                    json!({"event":"videoLost","start":range.start,"end":range.end}),
                    Vec::new(),
                ))
            }
            MediaEvent::Encoded(StreamEvent::VideoDiagnostic(diagnostic)) => {
                use psengine_stream::VideoLossReason;
                match diagnostic.reason {
                    VideoLossReason::Assembly | VideoLossReason::Gap => {
                        self.counters.assembly_failures += 1
                    }
                    VideoLossReason::Reference => self.counters.reference_failures += 1,
                    VideoLossReason::Bitstream => self.counters.bitstream_failures += 1,
                    VideoLossReason::Decoder => {}
                }
                Some(Packet::new(
                    EVENT,
                    generation,
                    json!({"event":"videoRecovery", "reason":diagnostic.reason.as_str(),
                    "start":diagnostic.range.start,"end":diagnostic.range.end,"received":diagnostic.received,
                    "required":diagnostic.required,"ageMs":diagnostic.age_ms,
                    "message":format!("video_loss reason={} frame={}-{} shards={}/{} ageMs={}",diagnostic.reason.as_str(),diagnostic.range.start,diagnostic.range.end,diagnostic.received,diagnostic.required,diagnostic.age_ms)}),
                    Vec::new(),
                ))
            }
            MediaEvent::Encoded(StreamEvent::RequestIdr) => {
                self.counters.idr_requests += 1;
                Some(Packet::new(
                    EVENT,
                    generation,
                    json!({"event":"videoRecovery", "reason":"idr", "attempt":self.counters.idr_requests,
                    "message":format!("video_recovery reason=idr attempt={}",self.counters.idr_requests)}),
                    Vec::new(),
                ))
            }
            MediaEvent::Network(report) => {
                self.counters.received += report.actual.received;
                self.counters.lost += report.actual.lost;
                self.counters.recovered += report.actual.recovered;
                None
            }
            MediaEvent::AudioChannelPending { kind, codec, unit_size, format, raw_pcm } => Some(Packet::new(
                EVENT, generation,
                json!({"event":"audioChannelPending","kind":kind,"codec":codec,"unitSize":unit_size,"rate":format.map(|f| f.rate),"channels":format.map(|f| f.channels),"rawPcm":raw_pcm}),
                Vec::new(),
            )),
            MediaEvent::ProtocolError(message) => Some(Packet::new(
                EVENT,
                generation,
                json!({"event":"mediaWarning","message":message}),
                Vec::new(),
            )),
            MediaEvent::Disconnected(message) => Some(Packet::new(
                EVENT,
                generation,
                json!({"event":"disconnected","message":message}),
                Vec::new(),
            )),
            _ => None,
        };
        Ok(packet.into_iter().collect())
    }
}

#[cfg(test)] mod controller_tests {use super::*;
    #[test] fn pending_audio_is_metadata_only_and_keeps_diagnostics_out_of_player_warnings() {
        let mut p=MediaPacketizer::new(psengine_stream::Codec::H264,60,MediaMode::AudioAndVideo);
        let packets=p.consume(MediaEvent::AudioChannelPending{kind:3,codec:5,unit_size:120,format:None,raw_pcm:Some(true)},8).unwrap();
        assert_eq!(packets[0].kind,EVENT);assert!(packets[0].data.is_empty());
        let metadata:serde_json::Value=serde_json::from_slice(packets[0].metadata.as_bytes()).unwrap();
        assert_eq!(metadata["event"],"audioChannelPending");assert_eq!(metadata["kind"],3);assert!(metadata.get("message").is_none());
    }
    #[test] fn feedback_and_haptics_use_distinct_packet_channels() {
        let mut p=MediaPacketizer::new(psengine_stream::Codec::H264,60,MediaMode::VideoOnly);
        let feedback=psengine_takion::device::DeviceFeedback::Rumble{left:10,right:20,unknown:0,tail:vec![]};
        let packets=p.consume(MediaEvent::Device(feedback),3).unwrap();assert_eq!(packets[0].kind,CONTROLLER);let metadata:serde_json::Value=serde_json::from_slice(packets[0].metadata.as_bytes()).unwrap();assert_eq!(metadata["feedback"]["kind"],"rumble");
        let unit=psengine_stream::EncodedAudio{frame:8,kind:AudioKind::Haptics,codec:0,data:vec![1,0,2,0],received:std::time::Instant::now(),recovered:false};let packets=p.consume(MediaEvent::Encoded(StreamEvent::Audio(unit)),3).unwrap();assert_eq!(packets[0].kind,HAPTICS);assert_eq!(packets[0].data,[1,0,2,0]);
        let q=crate::packets::PacketQueue::default();for _ in 0..16 {q.push(Packet::new(HAPTICS,3,json!({}),vec![0;4])).unwrap();}assert_eq!(q.dropped(),8);q.discard_media();assert!(q.pop(std::time::Duration::ZERO).is_none());
    }
}
