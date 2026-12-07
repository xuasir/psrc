//! 平台共用的原生媒体统计与生命周期反馈。
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Statistics {
    pub generation: u64,
    pub decoded: u64,
    pub submitted: u64,
    pub presented: u64,
    pub rejected: u64,
    pub stale: u64,
    pub replaced: u64,
    pub compressed_copies: u64,
    pub cpu_pixel_copies: u64,
    pub gpu_passes: u64,
    pub audio_played_frames: u64,
    pub audio_underruns: u64,
    pub audio_dropped_frames: u64,
    pub decode_p95_ms: f64,
    pub receive_submit_p95_ms: f64,
    pub submit_present_p95_ms: f64,
    pub fps: f64,
    pub audio_queued_ms: f64,
    pub width: u32,
    pub height: u32,
    pub pixel_format: u32,
    pub decode_queue: u32,
    pub gpu_in_flight: u32,
    pub display_ticks: u64,
    pub cadence_source: u32,
    pub drawable_unavailable: u64,
    pub audio_epoch: u64,
    pub audio_buffer_ms: u32,
    pub voice_processing: u32,
    pub av_mode: u32,
    pub audio_running: u32,
}
#[derive(Debug)]
pub enum Event {
    Presented(u64),
    DecoderRejected { generation: u64, frame: u16 },
    Warning(String),
    Failed { generation: u64, message: String },
    MicrophoneMuted(bool),
}
