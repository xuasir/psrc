//! Windows 媒体执行域；COM、MFT、WASAPI 与 GPU 资源始终在同一线程。
mod audio;
mod decoder;
mod endpoints;
mod gpu;
mod hdr;
mod microphone;
mod power;
mod runtime;
use crate::{
    diagnostics::{Event, Statistics},
    packets::*,
};
pub use audio::AudioDevice;
pub use power::AwakeGuard;
#[cfg(feature = "windows-smoke")]
#[derive(Clone, Copy)]
pub enum SmokeFault {
    GpuRemoved = 1,
    OutputInvalidated = 2,
    InputInvalidated = 4,
    DefaultOutputChanged = 8,
    DefaultInputChanged = 16,
    OutputRemoved = 32,
}
use runtime::Runtime;
use std::{
    collections::VecDeque,
    ffi::c_void,
    sync::{mpsc, Arc, Mutex},
    thread::{self, JoinHandle},
    time::Duration,
};
use windows::{
    core::Result as WinResult,
    Win32::{Foundation::HWND, Media::MediaFoundation::*, System::Com::*},
};

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub aspect: u32,
    pub preset: u32,
    pub sharpening: f64,
    pub av_mode: u32,
    pub audio_buffer_ms: u32,
    pub volume: f64,
    pub audio_muted: bool,
    pub output_device_id: Option<String>,
    pub input_device_id: Option<String>,
    pub voice_processing: bool,
    pub force_sdr: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            aspect: 0,
            preset: 1,
            sharpening: 0.3,
            av_mode: 0,
            audio_buffer_ms: 24,
            volume: 1.,
            audio_muted: false,
            output_device_id: None,
            input_device_id: None,
            voice_processing: true,
            force_sdr: false,
        }
    }
}
impl Settings {
    fn validate(&self) -> std::result::Result<(), String> {
        if self.aspect > 3
            || self.preset > 2
            || !self.sharpening.is_finite()
            || !(0.0..=1.0).contains(&self.sharpening)
            || self.av_mode > 2
            || !(5..=200).contains(&self.audio_buffer_ms)
            || !self.volume.is_finite()
            || !(0.0..=1.0).contains(&self.volume)
            || [&self.output_device_id, &self.input_device_id]
                .iter()
                .any(|id| {
                    id.as_ref()
                        .is_some_and(|id| id.contains('\0') || id.len() >= 1024)
                })
        {
            return Err("Windows 媒体配置无效".into());
        }
        Ok(())
    }
}
#[derive(Clone)]
struct Controls {
    settings: Settings,
    paused: bool,
    prohibited: bool,
    microphone_muted: bool,
    microphone_revision: u64,
}
#[derive(Default)]
struct Feedback {
    statistics: Statistics,
    events: VecDeque<Event>,
    microphone: VecDeque<[f32; 480]>,
}
struct Shared {
    queue: PacketQueue,
    controls: Mutex<Controls>,
    feedback: Mutex<Feedback>,
    #[cfg(feature = "windows-smoke")]
    faults: std::sync::atomic::AtomicU32,
}
impl Shared {
    fn microphone(&self, pcm: [f32; 480], revision: u64) {
        let controls = self.controls.lock().unwrap_or_else(|e| e.into_inner());
        if controls.paused || controls.microphone_muted || controls.microphone_revision != revision
        {
            return;
        }
        let mut feedback = self.feedback.lock().unwrap_or_else(|e| e.into_inner());
        if feedback.microphone.len() == 3 {
            feedback.microphone.pop_front();
        }
        feedback.microphone.push_back(pcm);
    }
    fn mute_microphone_after_failure(&self, revision: u64, error: windows::core::Error) {
        let mut controls = self.controls.lock().unwrap_or_else(|e| e.into_inner());
        if controls.microphone_revision != revision {
            return;
        }
        controls.microphone_muted = true;
        drop(controls);
        self.feedback
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .microphone
            .clear();
        let hint = if error.code() == windows::Win32::Foundation::E_ACCESSDENIED {
            "请在 Windows 设置 → 隐私和安全性 → 麦克风，开启麦克风访问及桌面应用访问"
        } else {
            "请重新选择输入设备，并检查系统麦克风权限"
        };
        self.event(Event::Warning(format!("Windows 麦克风访问失败（{}），{hint}", error.code())));
        self.event(Event::MicrophoneMuted(true));
    }
    fn event(&self, event: Event) {
        let mut feedback = self.feedback.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(event, Event::Warning(_)) {
            if let Some(index) = feedback
                .events
                .iter()
                .position(|e| matches!(e, Event::Warning(_)))
            {
                feedback.events.remove(index);
            }
        }
        if feedback.events.len() >= 64 {
            if let Some(index) = feedback
                .events
                .iter()
                .position(|e| !matches!(e, Event::Failed { .. }))
            {
                feedback.events.remove(index);
            } else if matches!(event, Event::Failed { .. }) {
                feedback.events.pop_front();
            } else {
                return;
            }
        }
        feedback.events.push_back(event);
    }
}
struct Com;
impl Com {
    unsafe fn new() -> WinResult<Self> {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        Ok(Self)
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}
struct Foundation;
impl Foundation {
    unsafe fn new() -> WinResult<Self> {
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        Ok(Self)
    }
}
impl Drop for Foundation {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
        }
    }
}

pub fn audio_devices() -> std::result::Result<Vec<AudioDevice>, String> {
    // 设置查询使用短生命期 MTA，避免改变 Tauri 主线程的 COM apartment。
    thread::spawn(|| unsafe {
        let _com = Com::new()?;
        audio::devices()
    })
    .join()
    .map_err(|_| "Windows 音频设备查询线程异常".to_string())?
    .map_err(|e| format!("Windows 音频设备查询失败：{e}"))
}

pub struct WindowsMedia {
    shared: Arc<Shared>,
    worker: Mutex<Option<JoinHandle<()>>>,
}
impl WindowsMedia {
    /// # Safety
    /// window 必须是有效的 Tauri HWND；调用 detach 等待执行域退出后才能销毁窗口。
    pub unsafe fn create(
        window: *mut c_void,
        settings: Settings,
    ) -> std::result::Result<Self, String> {
        settings.validate()?;
        if window.is_null() {
            return Err("Windows 原生视频窗口句柄缺失".into());
        }
        let shared = Arc::new(Shared {
            queue: PacketQueue::default(),
            controls: Mutex::new(Controls {
                settings,
                paused: false,
                prohibited: false,
                microphone_muted: true,
                microphone_revision: 0,
            }),
            feedback: Mutex::new(Feedback::default()),
            #[cfg(feature = "windows-smoke")]
            faults: std::sync::atomic::AtomicU32::new(0),
        });
        let state = shared.clone();
        let window = window as usize;
        let (sender, receiver) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("psrc-windows-media".into())
            .spawn(move || {
                let result = (|| -> WinResult<()> {
                    let _com = Com::new()?;
                    let _foundation = Foundation::new()?;
                    let controls = state
                        .controls
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    let mut runtime = Runtime::new(HWND(window as *mut c_void), controls)?;
                    let _ = sender.send(Ok(()));
                    if let Err(error) = runtime.run(&state) {
                        state.event(Event::Failed {
                            generation: runtime.statistics.generation,
                            message: format!("Windows 媒体执行失败：{error}"),
                        });
                    }
                    Ok(())
                })();
                if let Err(error) = result {
                    let _ = sender.send(Err(format!(
                        "Windows D3D11 / Media Foundation 初始化失败：{error}"
                    )));
                }
            })
            .map_err(|e| e.to_string())?;
        let media = Self {
            shared,
            worker: Mutex::new(Some(worker)),
        };
        match receiver.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => Ok(media),
            Ok(Err(error)) => Err(error),
            Err(_) => Err("Windows 媒体初始化超时".into()),
        }
    }
    #[cfg(feature = "windows-smoke")]
    pub fn inject_fault(&self, fault: SmokeFault) {
        self.shared
            .faults
            .fetch_or(fault as u32, std::sync::atomic::Ordering::Release);
    }
    #[cfg(feature = "windows-smoke")]
    pub fn microphone_revision(&self) -> u64 {
        self.shared
            .controls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .microphone_revision
    }
    pub fn consume(&self, packet: Packet) {
        let generation = packet.generation;
        if let Err(message) = self.shared.queue.push(packet) {
            self.shared.event(Event::Failed {
                generation,
                message,
            });
        }
    }
    pub fn configure(&self, settings: Settings) -> std::result::Result<(), String> {
        settings.validate()?;
        let mut controls = self
            .shared
            .controls
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if controls.settings.av_mode != settings.av_mode {
            return Err("音视频模式切换需要重新建连".into());
        }
        if controls.settings.input_device_id != settings.input_device_id
            || controls.settings.voice_processing != settings.voice_processing
        {
            controls.microphone_revision = controls.microphone_revision.wrapping_add(1);
            self.shared
                .feedback
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .microphone
                .clear();
        }
        controls.settings = settings;
        Ok(())
    }
    pub fn pause(&self, paused: bool) {
        let mut controls = self
            .shared
            .controls
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        controls.paused = paused;
        if paused {
            controls.microphone_revision = controls.microphone_revision.wrapping_add(1);
            self.shared
                .feedback
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .microphone
                .clear();
            self.shared.queue.discard_media();
        }
    }
    pub fn set_display_prohibited(&self, prohibited: bool) {
        self.shared
            .controls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .prohibited = prohibited;
    }
    pub fn set_microphone_muted(&self, muted: bool) {
        let mut controls = self
            .shared
            .controls
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        controls.microphone_muted = muted;
        controls.microphone_revision = controls.microphone_revision.wrapping_add(1);
        self.shared
            .feedback
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .microphone
            .clear();
        // 成功开启由实际采集 Start 后反馈；静音请求即时确认。
        if muted {
            self.shared.event(Event::MicrophoneMuted(true));
        }
    }
    pub fn statistics(&self) -> Statistics {
        self.shared
            .feedback
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .statistics
    }
    pub fn take_events(&self) -> Vec<Event> {
        self.shared
            .feedback
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .events
            .drain(..)
            .collect()
    }
    pub fn take_microphone(&self) -> Vec<[f32; 480]> {
        let controls = self
            .shared
            .controls
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut feedback = self
            .shared
            .feedback
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if controls.paused || controls.microphone_muted {
            feedback.microphone.clear();
        }
        feedback.microphone.drain(..).collect()
    }
    pub fn detach(&self) {
        self.shared.queue.close();
        if let Some(worker) = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = worker.join();
        }
    }
}
impl Drop for WindowsMedia {
    fn drop(&mut self) {
        self.detach();
    }
}
