//! 媒体包、解码输出与 DXGI/WASAPI 节拍的单执行域状态机。
use super::*;
use super::{
    audio::Audio,
    decoder::{Decoder, VideoConfig},
    endpoints::{Endpoints, INPUT, OUTPUT},
    gpu::Gpu,
    microphone::Microphone,
};
use crate::color::HdrMetadata;
use crate::recovery::Retry;
use serde_json::Value;
use std::{collections::BTreeMap, time::Instant};

struct Candidate {
    sample: IMFSample,
    source: (u32, u32),
    fps: u32,
    received_ns: u64,
    hdr: bool,
    metadata: HdrMetadata,
}
pub(super) struct Runtime {
    // 字段按 decoder -> GPU 顺序释放，整个 Runtime 在 MFShutdown 前析构。
    decoder: Option<(u32, Decoder)>,
    audio: Option<Audio>,
    microphone: Option<Microphone>,
    gpu: Option<Gpu>,
    endpoints: Endpoints,
    window: HWND,
    gpu_retry: Retry,
    output_retry: Retry,
    input_retry: Retry,
    endpoint_pending: u32,
    endpoint_deadline: Option<Instant>,
    configs: BTreeMap<u32, VideoConfig>,
    audio_format: Option<(u32, u32)>,
    controls: Controls,
    pub(super) statistics: Statistics,
    pending_input: Option<Packet>,
    latest: Option<Candidate>,
    pending_present: VecDeque<(u32, u64)>,
    last_frame: u16,
    waiting_idr: bool,
    first_presented: bool,
    clock: Instant,
    blanked: bool,
    input_progress: Instant,
    presented_baseline: u64,
    input_times: VecDeque<(i64, u64, u64)>,
    latencies: [VecDeque<f64>; 3],
    hdr_metadata: HdrMetadata,
    hdr_mode: Option<bool>,
}
impl Runtime {
    pub(super) unsafe fn new(window: HWND, controls: Controls) -> WinResult<Self> {
        let gpu = if controls.settings.av_mode == 2 {
            None
        } else {
            Some(Gpu::new(window)?)
        };
        Ok(Self {
            decoder: None,
            audio: None,
            microphone: None,
            gpu,
            endpoints: Endpoints::new(&controls.settings)?,
            window,
            gpu_retry: Retry::default(),
            output_retry: Retry::default(),
            input_retry: Retry::default(),
            endpoint_pending: 0,
            endpoint_deadline: None,
            configs: BTreeMap::new(),
            audio_format: None,
            controls,
            statistics: Statistics::default(),
            pending_input: None,
            latest: None,
            pending_present: VecDeque::new(),
            last_frame: 0,
            waiting_idr: true,
            first_presented: false,
            clock: Instant::now(),
            blanked: false,
            input_progress: Instant::now(),
            presented_baseline: 0,
            input_times: VecDeque::new(),
            latencies: std::array::from_fn(|_| VecDeque::new()),
            hdr_metadata: HdrMetadata::default(),
            hdr_mode: None,
        })
    }
    unsafe fn clear(&mut self) {
        self.decoder = None;
        self.pending_input = None;
        self.latest = None;
        self.pending_present.clear();
        self.waiting_idr = true;
        self.input_times.clear();
        self.microphone = None;
        self.input_retry.reset();
        self.output_retry.reset();
        if let Some(audio) = &mut self.audio {
            audio.reset();
        }
        self.statistics.decode_queue = 0;
        self.statistics.gpu_in_flight = 0;
        self.statistics.audio_running = 0;
        self.statistics.audio_queued_ms = 0.;
    }
    pub(super) unsafe fn run(&mut self, shared: &Shared) -> WinResult<()> {
        while !shared.queue.is_closed() {
            let controls = shared
                .controls
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if controls.paused != self.controls.paused {
                self.clear();
            }
            if controls.prohibited && !self.controls.prohibited {
                self.latest = None;
            }
            if controls.settings.output_device_id != self.controls.settings.output_device_id
                || controls.settings.audio_buffer_ms != self.controls.settings.audio_buffer_ms
            {
                self.audio = None;
                self.output_retry.reset();
                self.endpoints
                    .selected(OUTPUT, controls.settings.output_device_id.clone(), None);
                self.reset_audio_statistics();
            }
            if controls.microphone_revision != self.controls.microphone_revision {
                self.microphone = None;
                self.input_retry.reset();
                self.endpoints
                    .selected(INPUT, controls.settings.input_device_id.clone(), None);
            }
            self.controls = controls;
            #[cfg(feature = "windows-smoke")]
            self.smoke_faults(shared)?;
            self.endpoint_changes(shared);
            self.microphone_tick(shared);
            if self.controls.paused {
                shared
                    .feedback
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .statistics = self.statistics;
                let _ = shared.queue.pop(Duration::from_millis(2));
                continue;
            }
            if let Some(frame) = shared
                .queue
                .take_video_rejection(self.statistics.generation)
            {
                self.reject(shared, frame);
            }
            if self.pending_input.is_some()
                && self.input_progress.elapsed() > Duration::from_secs(1)
            {
                self.reject(shared, self.last_frame);
            }
            if let Err(error) = self.video_tick(shared) {
                self.video_error(shared, error)?;
            }
            let ready = self
                .decoder
                .as_ref()
                .is_none_or(|(_, decoder)| decoder.accepts_input());
            let packet = if self.pending_input.is_some() && ready {
                self.pending_input.take()
            } else if self.pending_input.is_none() {
                shared.queue.pop(Duration::from_millis(1))
            } else {
                thread::sleep(Duration::from_millis(1));
                None
            };
            if let Some(packet) = packet {
                if let Err(error) = self.packet(shared, packet) {
                    self.video_error(shared, error)?;
                }
            }
            if let Err(error) = self.video_tick(shared) {
                self.video_error(shared, error)?;
            }
            self.audio_tick(shared);
            self.statistics.audio_buffer_ms = self.controls.settings.audio_buffer_ms;
            self.statistics.av_mode = self.controls.settings.av_mode;
            self.statistics.voice_processing = self.controls.settings.voice_processing.into();
            self.statistics.decode_queue = self.pending_input.is_some().into();
            self.statistics.fps = (self.statistics.presented - self.presented_baseline) as f64
                / self.clock.elapsed().as_secs_f64().max(0.001);
            shared
                .feedback
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .statistics = self.statistics;
        }
        self.clear();
        Ok(())
    }

    unsafe fn video_tick(&mut self, shared: &Shared) -> WinResult<()> {
        if self.controls.settings.av_mode == 2 {
            return Ok(());
        }
        if self.gpu.is_none() && self.gpu_retry.ready(Instant::now()) {
            self.gpu_retry.attempt();
            match Gpu::new(self.window) {
                Ok(gpu) => {
                    self.gpu = Some(gpu);
                    self.blanked = false;
                    self.hdr_mode = None;
                    self.reject(shared, self.last_frame);
                    shared.event(Event::Warning(
                        "Windows GPU 已重建，正在恢复视频参考帧".into(),
                    ));
                }
                Err(error) => self.gpu_failed(shared, error)?,
            }
        }
        if let Some(gpu) = &self.gpu {
            gpu.check_device()?;
        }
        self.decode_output(shared)?;
        self.display(shared)
    }
    unsafe fn video_error(
        &mut self,
        shared: &Shared,
        error: windows::core::Error,
    ) -> WinResult<()> {
        if gpu_error(&error)
            || self
                .gpu
                .as_ref()
                .is_some_and(|gpu| gpu.check_device().is_err())
        {
            self.gpu_failed(shared, error)
        } else {
            Err(error)
        }
    }
    unsafe fn gpu_failed(&mut self, shared: &Shared, error: windows::core::Error) -> WinResult<()> {
        // 先归还 MF sample/纹理，再销毁旧设备与交换链，配置保留供本代次 IDR 使用。
        self.decoder = None;
        self.latest = None;
        self.pending_input = None;
        self.pending_present.clear();
        self.input_times.clear();
        self.waiting_idr = true;
        self.statistics.decode_queue = 0;
        self.statistics.gpu_in_flight = 0;
        self.gpu = None;
        shared.queue.discard_video();
        if self.gpu_retry.fail(Instant::now()) {
            shared.event(Event::Warning(format!(
                "Windows GPU 设备失效，正在有界重建：{}",
                error.code()
            )));
            Ok(())
        } else {
            Err(error)
        }
    }
    fn reset_audio_statistics(&mut self) {
        self.statistics.audio_running = 0;
        self.statistics.audio_queued_ms = 0.;
    }
    fn output_failed(&mut self, shared: &Shared, error: windows::core::Error) {
        self.audio = None;
        self.reset_audio_statistics();
        self.endpoints.selected(
            OUTPUT,
            self.controls.settings.output_device_id.clone(),
            None,
        );
        let message = if self.output_retry.fail(Instant::now()) {
            "Windows 播放设备失效，正在恢复音频"
        } else {
            "Windows 音频恢复预算已耗尽，等待设备变化或重新选择设备"
        };
        shared.event(Event::Warning(format!("{message}：{}", error.code())));
    }
    unsafe fn audio_tick(&mut self, shared: &Shared) {
        if self.audio.is_none() && self.output_retry.ready(Instant::now()) {
            if let Some((channels, rate)) = self.audio_format {
                let recovering = self.output_retry.attempt();
                match Audio::new(channels, rate, &self.controls.settings) {
                    Ok(audio) => {
                        self.endpoints.selected(
                            OUTPUT,
                            self.controls.settings.output_device_id.clone(),
                            Some(audio.endpoint_id.clone()),
                        );
                        self.audio = Some(audio);
                        self.statistics.audio_epoch += 1;
                        if recovering {
                            shared.event(Event::Warning("Windows 播放设备已恢复".into()));
                        }
                    }
                    Err(error) => self.output_failed(shared, error),
                }
            }
        }
        if let Some(audio) = &mut self.audio {
            let played = self.statistics.audio_played_frames;
            match audio.tick(&self.controls.settings, &mut self.statistics) {
                Ok(()) if self.statistics.audio_played_frames > played => {
                    self.output_retry.healthy(Instant::now())
                }
                Ok(()) => {}
                Err(error) => self.output_failed(shared, error),
            }
        }
    }
    fn endpoint_changes(&mut self, shared: &Shared) {
        let now = Instant::now();
        let arrived = self.endpoints.take();
        if arrived != 0 {
            self.endpoint_pending |= arrived;
            self.endpoint_deadline
                .get_or_insert(now + Duration::from_millis(50));
        }
        if self.endpoint_deadline.is_none_or(|deadline| now < deadline) {
            return;
        }
        let changed = std::mem::take(&mut self.endpoint_pending);
        self.endpoint_deadline = None;
        if changed & OUTPUT != 0 {
            self.audio = None;
            self.output_retry.reset();
            self.reset_audio_statistics();
            self.endpoints.selected(
                OUTPUT,
                self.controls.settings.output_device_id.clone(),
                None,
            );
        }
        if changed & INPUT != 0 {
            self.microphone = None;
            self.input_retry.reset();
            let mut controls = shared.controls.lock().unwrap_or_else(|e| e.into_inner());
            if controls.microphone_revision == self.controls.microphone_revision {
                controls.microphone_revision = controls.microphone_revision.wrapping_add(1);
                self.controls.microphone_revision = controls.microphone_revision;
            }
            shared
                .feedback
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .microphone
                .clear();
            self.endpoints
                .selected(INPUT, self.controls.settings.input_device_id.clone(), None);
        }
    }
    #[cfg(feature = "windows-smoke")]
    unsafe fn smoke_faults(&mut self, shared: &Shared) -> WinResult<()> {
        use windows::{
            core::Error,
            Win32::{
                Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED,
                Media::Audio::AUDCLNT_E_DEVICE_INVALIDATED,
            },
        };
        let faults = shared.faults.swap(0, std::sync::atomic::Ordering::AcqRel);
        if faults & SmokeFault::GpuRemoved as u32 != 0 {
            self.video_error(shared, Error::from_hresult(DXGI_ERROR_DEVICE_REMOVED))?;
        }
        if faults & SmokeFault::OutputInvalidated as u32 != 0 {
            self.output_failed(shared, Error::from_hresult(AUDCLNT_E_DEVICE_INVALIDATED));
        }
        if faults & SmokeFault::InputInvalidated as u32 != 0 {
            self.input_failed(
                shared,
                self.controls.microphone_revision,
                Error::from_hresult(AUDCLNT_E_DEVICE_INVALIDATED),
            );
        }
        if faults & SmokeFault::DefaultOutputChanged as u32 != 0 {
            self.endpoints.simulate_default_change(false)?;
        }
        if faults & SmokeFault::DefaultInputChanged as u32 != 0 {
            self.endpoints.simulate_default_change(true)?;
        }
        if faults & SmokeFault::OutputRemoved as u32 != 0 {
            self.endpoints.simulate_output_removal()?;
        }
        Ok(())
    }
    unsafe fn reject(&mut self, shared: &Shared, frame: u16) {
        self.decoder = None;
        self.latest = None;
        self.pending_input = None;
        self.waiting_idr = true;
        self.input_times.clear();
        self.statistics.rejected += 1;
        shared.event(Event::DecoderRejected {
            generation: self.statistics.generation,
            frame,
        });
    }
    unsafe fn microphone_tick(&mut self, shared: &Shared) {
        let revision = self.controls.microphone_revision;
        if self
            .microphone
            .as_ref()
            .is_some_and(|mic| mic.revision != revision)
        {
            self.microphone = None;
            self.input_retry.reset();
        }
        if self.controls.paused || self.controls.microphone_muted {
            self.microphone = None;
            return;
        }
        if self.microphone.is_none() && self.input_retry.ready(Instant::now()) {
            self.microphone = None;
            shared
                .feedback
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .microphone
                .clear();
            self.input_retry.attempt();
            match Microphone::new(&self.controls.settings, revision) {
                Ok(mic) => {
                    let controls = shared.controls.lock().unwrap_or_else(|e| e.into_inner());
                    if !controls.paused
                        && !controls.microphone_muted
                        && controls.microphone_revision == revision
                        && controls.settings.input_device_id
                            == self.controls.settings.input_device_id
                        && controls.settings.voice_processing
                            == self.controls.settings.voice_processing
                    {
                        if mic.raw_fallback {
                            shared.event(Event::Warning("当前输入设备采用系统标准采集模式".into()));
                        }
                        self.endpoints.selected(
                            INPUT,
                            self.controls.settings.input_device_id.clone(),
                            Some(mic.endpoint_id.clone()),
                        );
                        self.microphone = Some(mic);
                        shared.event(Event::MicrophoneMuted(false));
                    }
                }
                Err(error) => {
                    self.input_failed(shared, revision, error);
                    return;
                }
            }
        }
        let Some(microphone) = self.microphone.as_mut() else {
            return;
        };
        match microphone.tick(shared) {
            Ok(true) => self.input_retry.healthy(Instant::now()),
            Ok(false) => {}
            Err(error) => self.input_failed(shared, revision, error),
        }
    }
    fn input_failed(&mut self, shared: &Shared, revision: u64, error: windows::core::Error) {
        self.microphone = None;
        shared
            .feedback
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .microphone
            .clear();
        self.endpoints
            .selected(INPUT, self.controls.settings.input_device_id.clone(), None);
        if audio_device_error(&error) && self.input_retry.fail(Instant::now()) {
            shared.event(Event::Warning(format!(
                "Windows 输入设备失效，正在恢复采集：{}",
                error.code()
            )));
        } else {
            shared.mute_microphone_after_failure(revision, error);
        }
    }
    unsafe fn packet(&mut self, shared: &Shared, packet: Packet) -> WinResult<()> {
        if packet.generation < self.statistics.generation {
            self.statistics.stale += 1;
            return Ok(());
        }
        if packet.generation > self.statistics.generation {
            self.clear();
            let mut controls = shared.controls.lock().unwrap_or_else(|e| e.into_inner());
            controls.microphone_revision = controls.microphone_revision.wrapping_add(1);
            self.controls.microphone_revision = controls.microphone_revision;
            shared
                .feedback
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .microphone
                .clear();
            drop(controls);
            self.configs.clear();
            self.audio = None;
            self.audio_format = None;
            self.gpu_retry.reset();
            // 共享播放器以累计音频计数判断新代次首媒体，保留计数并重新锚定 FPS。
            self.statistics.generation = packet.generation;
            self.presented_baseline = self.statistics.presented;
            self.first_presented = false;
            self.clock = Instant::now();
            self.hdr_metadata = HdrMetadata::default();
            self.hdr_mode = None;
        }
        let metadata: Value =
            serde_json::from_slice(packet.metadata.as_bytes()).map_err(|_| invalid())?;
        match packet.kind {
            VIDEO_CONFIG if self.controls.settings.av_mode != 2 => {
                let profile = number(&metadata, "profile")?;
                let config = VideoConfig {
                    width: number(&metadata, "width")?,
                    height: number(&metadata, "height")?,
                    fps: number(&metadata, "fps")?,
                    hevc: matches!(metadata["codec"].as_str(), Some("hevc" | "hevcHdr")),
                    hdr: metadata["codec"] == "hevcHdr",
                    header: packet.data.clone(),
                };
                if profile >= 8
                    || config.width == 0
                    || config.height == 0
                    || config.width > 8192
                    || config.height > 8192
                    || !(1..=120).contains(&config.fps)
                    || config.header.is_empty()
                    || config.header.len() > 65536
                    || !matches!(
                        metadata["codec"].as_str(),
                        Some("h264" | "hevc" | "hevcHdr")
                    )
                {
                    return Err(invalid());
                }
                if self
                    .decoder
                    .as_ref()
                    .is_some_and(|(active, _)| *active == profile)
                {
                    self.decoder = None;
                    self.latest = None;
                    self.waiting_idr = true;
                    self.input_times.clear();
                }
                self.configs.insert(profile, config);
                if metadata["codec"] == "hevcHdr" {
                    self.hdr_metadata.update_hevc(&packet.data);
                }
            }
            VIDEO if self.controls.settings.av_mode != 2 => {
                if self.gpu.is_none() {
                    self.statistics.stale += 1;
                    return Ok(());
                }
                let profile = number(&metadata, "profile")?;
                let independent = metadata["independent"].as_bool().unwrap_or(false);
                self.last_frame = packet.frame.unwrap_or(0);
                if self.waiting_idr && !independent {
                    self.statistics.stale += 1;
                    return Ok(());
                }
                if self
                    .decoder
                    .as_ref()
                    .is_none_or(|(active, _)| *active != profile)
                {
                    if !independent {
                        self.reject(shared, self.last_frame);
                        return Ok(());
                    }
                    let config = self.configs.get(&profile).ok_or_else(invalid)?.clone();
                    self.decoder =
                        Some((profile, Decoder::new(self.gpu.as_ref().unwrap(), config)?));
                    self.input_times.clear();
                    self.input_progress = Instant::now();
                }
                let decoder = &mut self.decoder.as_mut().unwrap().1;
                if decoder.config.hdr {
                    self.hdr_metadata.update_hevc(&packet.data);
                }
                if !decoder.accepts_input() {
                    self.pending_input = Some(packet);
                    return Ok(());
                }
                match decoder.input(&packet.data, independent) {
                    Ok(timestamp) => {
                        if self.input_times.len() == 64 {
                            self.input_times.pop_front();
                        }
                        self.input_times.push_back((
                            timestamp,
                            now_ns(),
                            metadata["firstReceiveNs"].as_u64().unwrap_or(0),
                        ));
                        self.statistics.compressed_copies += 1;
                        self.waiting_idr = false;
                        self.input_progress = Instant::now();
                    }
                    Err(error) if error.code() == MF_E_NOTACCEPTING => {
                        self.pending_input = Some(packet);
                    }
                    Err(error) if gpu_error(&error) => return Err(error),
                    Err(_) => self.reject(shared, self.last_frame),
                }
            }
            AUDIO_CONFIG if self.controls.settings.av_mode != 1 => {
                let format = (number(&metadata, "channels")?, number(&metadata, "rate")?);
                if !(1..=2).contains(&format.0) || format.1 != 48000 {
                    return Err(invalid());
                }
                self.audio = None;
                self.output_retry.reset();
                self.audio_format = Some(format);
                self.reset_audio_statistics();
            }
            AUDIO if self.controls.settings.av_mode != 1 => {
                if let Some(audio) = &mut self.audio {
                    audio.push(&packet.data, &self.controls.settings, &mut self.statistics)?;
                } else if let Some((channels, _)) = self.audio_format {
                    self.statistics.audio_dropped_frames +=
                        (packet.data.len() / 4 / channels as usize) as u64;
                }
            }
            EVENT => {
                if let Some(message) = metadata["message"].as_str() {
                    shared.event(Event::Warning(message.chars().take(512).collect()));
                }
            }
            _ => {}
        }
        Ok(())
    }
    unsafe fn decode_output(&mut self, shared: &Shared) -> WinResult<()> {
        let Some((_, decoder)) = &mut self.decoder else {
            return Ok(());
        };
        decoder.poll()?;
        for _ in 0..8 {
            match decoder.output() {
                Ok(Some(sample)) => {
                    let received_ns = if let Some(index) =
                        sample.GetSampleTime().ok().and_then(|time| {
                            self.input_times
                                .iter()
                                .position(|(timestamp, _, _)| *timestamp == time)
                        }) {
                        let (_, submitted, received) = self.input_times.remove(index).unwrap();
                        self.statistics.decode_p95_ms = latency(&mut self.latencies[0], submitted);
                        received
                    } else {
                        0
                    };
                    self.statistics.decoded += 1;
                    self.statistics.width = decoder.config.width;
                    self.statistics.height = decoder.config.height;
                    let candidate = Candidate {
                        sample,
                        source: (decoder.config.width, decoder.config.height),
                        fps: decoder.config.fps,
                        received_ns,
                        hdr: decoder.config.hdr,
                        metadata: self.hdr_metadata,
                    };
                    if !self.controls.prohibited {
                        if self.latest.replace(candidate).is_some() {
                            self.statistics.replaced += 1;
                        }
                    }
                }
                Ok(None) => break,
                Err(error) if gpu_error(&error) => return Err(error),
                Err(_) => {
                    self.reject(shared, self.last_frame);
                    break;
                }
            }
        }
        Ok(())
    }
    unsafe fn display(&mut self, shared: &Shared) -> WinResult<()> {
        let Some(gpu) = &mut self.gpu else {
            return Ok(());
        };
        if let Some(count) = gpu.presented_count() {
            while self
                .pending_present
                .front()
                .is_some_and(|(id, _)| count.wrapping_sub(*id) < 0x8000_0000)
            {
                let (_, submitted) = self.pending_present.pop_front().unwrap();
                self.statistics.presented += 1;
                self.gpu_retry.healthy(Instant::now());
                self.statistics.submit_present_p95_ms = latency(&mut self.latencies[2], submitted);
                if !self.first_presented {
                    self.first_presented = true;
                    shared.event(Event::Presented(self.statistics.generation));
                }
            }
        }
        if self.controls.prohibited {
            if !self.blanked && gpu.frame_ready() {
                self.blanked = gpu.black()?;
            }
            return Ok(());
        }
        self.blanked = false;
        if self.latest.is_none() || !gpu.frame_ready() {
            return Ok(());
        }
        let candidate = self.latest.as_ref().unwrap();
        let received = candidate.received_ns;
        let submitted = now_ns();
        if let Some((id, format)) = gpu.present(
            &candidate.sample,
            candidate.source,
            candidate.fps,
            &self.controls.settings,
            candidate.hdr,
            candidate.metadata,
        )? {
            if candidate.hdr && self.hdr_mode != Some(gpu.hdr_output()) {
                self.hdr_mode = Some(gpu.hdr_output());
                shared.event(Event::Warning(
                    if gpu.hdr_output() {
                        "当前以 HDR10 输出"
                    } else {
                        "当前将 HDR 映射至 SDR 显示"
                    }
                    .into(),
                ));
            }
            let passes = if candidate.hdr { 2 } else { 1 };
            self.latest = None;
            self.statistics.submitted += 1;
            self.statistics.gpu_passes += passes;
            self.statistics.pixel_format = format;
            self.statistics.display_ticks += 1;
            self.statistics.cadence_source = 3;
            if received > 0 {
                self.statistics.receive_submit_p95_ms = latency(&mut self.latencies[1], received);
            }
            if self.pending_present.len() == 8 {
                self.pending_present.pop_front();
                self.statistics.replaced += 1;
            }
            self.pending_present.push_back((id, submitted));
        }
        self.statistics.gpu_in_flight = self.pending_present.len() as u32;
        Ok(())
    }
}
fn gpu_error(error: &windows::core::Error) -> bool {
    use windows::Win32::Graphics::Dxgi::{
        DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET,
    };
    [
        DXGI_ERROR_DEVICE_HUNG,
        DXGI_ERROR_DEVICE_REMOVED,
        DXGI_ERROR_DEVICE_RESET,
        MF_E_DXGI_NEW_VIDEO_DEVICE,
        MF_E_DXGI_DEVICE_NOT_INITIALIZED,
    ]
    .contains(&error.code())
}
fn audio_device_error(error: &windows::core::Error) -> bool {
    use windows::{core::HRESULT, Win32::Media::Audio::*};
    [
        AUDCLNT_E_DEVICE_INVALIDATED,
        AUDCLNT_E_RESOURCES_INVALIDATED,
        AUDCLNT_E_SERVICE_NOT_RUNNING,
        HRESULT(0x80070490u32 as i32),
        HRESULT(0x8007048fu32 as i32),
    ]
    .contains(&error.code())
}
fn invalid() -> windows::core::Error {
    windows::core::Error::from_hresult(windows::Win32::Foundation::E_INVALIDARG)
}
fn number(value: &Value, key: &str) -> WinResult<u32> {
    value[key]
        .as_u64()
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(invalid)
}

fn latency(samples: &mut VecDeque<f64>, start: u64) -> f64 {
    if samples.len() == 128 {
        samples.pop_front();
    }
    samples.push_back(now_ns().saturating_sub(start) as f64 / 1_000_000.);
    let mut sorted: Vec<f64> = samples.iter().copied().collect();
    sorted.sort_by(f64::total_cmp);
    sorted[((sorted.len() * 95).div_ceil(100) - 1).min(sorted.len() - 1)]
}
