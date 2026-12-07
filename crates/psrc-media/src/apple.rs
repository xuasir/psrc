//! Tauri 原生窗口与共享 Apple 媒体的窄桥接；编码包所有权直接移交。
use crate::packets::{PSRCMediaPacket, Packet};
use std::{
    collections::VecDeque,
    ffi::{c_char, c_void, CStr, CString},
    ptr::NonNull,
    sync::Mutex,
};

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub aspect: u32,
    pub preset: u32,
    pub display_p3: u32,
    pub tone_mapping: u32,
    pub sharpening: f64,
    pub audio_buffer_ms: u32,
    pub voice_processing: u32,
    pub av_mode: u32,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            aspect: 0,
            preset: 1,
            display_p3: 1,
            tone_mapping: 0,
            sharpening: 0.3,
            audio_buffer_ms: 24,
            voice_processing: 1,
            av_mode: 0,
        }
    }
}
pub use crate::diagnostics::{Event, Statistics};
struct Feedback {
    events: VecDeque<Event>,
    microphone: VecDeque<[f32; 480]>,
    microphone_muted: bool,
    paused: bool,
}
impl Default for Feedback {
    fn default() -> Self {
        Self {
            events: VecDeque::new(),
            microphone: VecDeque::new(),
            microphone_muted: true,
            paused: false,
        }
    }
}
struct Callbacks(Mutex<Feedback>);
type EventCallback = unsafe extern "C" fn(*mut c_void, u32, u64, u16, *const c_char);
type MicrophoneCallback = unsafe extern "C" fn(*mut c_void, *const f32, usize) -> i32;

extern "C" {
    fn psrc_apple_media_create(
        window: *mut c_void,
        library: *const u8,
        length: usize,
        settings: *const Settings,
        event: EventCallback,
        microphone: MicrophoneCallback,
        context: *mut c_void,
        output: *mut *mut c_void,
        error: *mut c_char,
        capacity: usize,
    ) -> i32;
    fn psrc_apple_media_push(handle: *mut c_void, packet: *const PSRCMediaPacket);
    fn psrc_apple_media_configure(handle: *mut c_void, settings: *const Settings) -> i32;
    fn psrc_apple_media_pause(handle: *mut c_void, paused: i32);
    fn psrc_apple_media_display(handle: *mut c_void, prohibited: i32);
    fn psrc_apple_media_microphone(handle: *mut c_void, muted: i32);
    fn psrc_apple_media_statistics(handle: *mut c_void, output: *mut Statistics);
    fn psrc_apple_media_detach(handle: *mut c_void);
    fn psrc_apple_media_destroy(handle: *mut c_void);
    fn psrc_apple_audio_devices(output: *mut c_char, capacity: usize) -> i32;
    fn psrc_apple_media_audio(handle: *mut c_void, volume: f64, muted: i32, output: *const c_char, input: *const c_char) -> i32;
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct AudioDevice {
    pub id: String, pub name: String, pub input: bool, pub output: bool,
    #[serde(default, rename = "controllerAudio")]
    pub controller_audio: bool,
}
pub fn audio_devices() -> Result<Vec<AudioDevice>, String> {
    let mut bytes = vec![0 as c_char; 64 * 1024];
    let written = unsafe { psrc_apple_audio_devices(bytes.as_mut_ptr(), bytes.len()) };
    if written < 0 { return Err("系统音频设备查询失败".into()); }
    let mut devices: Vec<AudioDevice> = serde_json::from_slice(unsafe { std::slice::from_raw_parts(bytes.as_ptr().cast::<u8>(), written as usize) })
        .map_err(|_| "系统音频设备响应无效".to_string())?;
    for device in &mut devices {
        device.controller_audio = crate::audio_route::is_controller_audio_name(&device.name);
    }
    Ok(devices)
}

unsafe extern "C" fn event(
    context: *mut c_void,
    kind: u32,
    generation: u64,
    frame: u16,
    message: *const c_char,
) {
    let callbacks = &*context.cast::<Callbacks>();
    let text = || {
        if message.is_null() {
            String::new()
        } else {
            CStr::from_ptr(message).to_string_lossy().into_owned()
        }
    };
    let event = match kind {
        1 => Event::Presented(generation),
        2 => Event::DecoderRejected { generation, frame },
        3 => Event::Warning(text()),
        4 => Event::Failed {
            generation,
            message: text(),
        },
        5 => Event::MicrophoneMuted(frame != 0),
        _ => return,
    };
    let mut feedback = callbacks.0.lock().unwrap_or_else(|e| e.into_inner());
    if let Event::MicrophoneMuted(muted) = event {
        feedback.microphone_muted = muted;
        feedback.microphone.clear();
    }
    // 恢复/终结与首帧保留；警告合并为最后一项，队列容量固定。
    if feedback.events.len() >= 64 {
        if let Some(index) = feedback
            .events
            .iter()
            .position(|e| matches!(e, Event::Warning(_)))
        {
            feedback.events.remove(index);
        } else {
            if matches!(event, Event::Warning(_)) {
                return;
            }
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
    }
    feedback.events.push_back(event);
}
unsafe extern "C" fn microphone(context: *mut c_void, samples: *const f32, length: usize) -> i32 {
    if samples.is_null() || length != 480 {
        return -1;
    }
    let mut pcm = [0.; 480];
    pcm.copy_from_slice(std::slice::from_raw_parts(samples, length));
    if pcm.iter().any(|v| !v.is_finite()) {
        return -1;
    }
    let callbacks = &*context.cast::<Callbacks>();
    let mut feedback = callbacks.0.lock().unwrap_or_else(|e| e.into_inner());
    if feedback.microphone_muted || feedback.paused {
        return -1;
    }
    if feedback.microphone.len() == 3 {
        feedback.microphone.pop_front();
    }
    feedback.microphone.push_back(pcm);
    0
}

pub struct AppleMedia {
    handle: Mutex<NonNull<c_void>>,
    callbacks: Box<Callbacks>,
}
// Swift 的解码/音频/呈现各有执行域，所有 C 调用在此短时串行化。
unsafe impl Send for AppleMedia {}
unsafe impl Sync for AppleMedia {}
impl AppleMedia {
    pub fn configure_audio(&self, volume: f64, muted: bool, output: Option<&str>, input: Option<&str>) -> Result<(), String> {
        let output = CString::new(output.unwrap_or("")).map_err(|_| "音频设备 UID 无效")?;
        let input = CString::new(input.unwrap_or("")).map_err(|_| "录音设备 UID 无效")?;
        let handle = self.handle.lock().unwrap_or_else(|e| e.into_inner());
        if unsafe { psrc_apple_media_audio(handle.as_ptr(), volume, muted.into(), output.as_ptr(), input.as_ptr()) } == 0 { Ok(()) }
        else { Err("音频设备或配置不可用，请选择当前系统设备后重试".into()) }
    }
    /// # Safety
    /// 主线程调用；window 为 Tauri 当前持有的 NSWindow，空值用于解码诊断。
    pub unsafe fn create(window: *mut c_void, settings: Settings) -> Result<Self, String> {
        let library = include_bytes!(concat!(env!("OUT_DIR"), "/PSVideo.metallib"));
        let mut callbacks = Box::new(Callbacks(Mutex::new(Feedback::default())));
        let mut output = std::ptr::null_mut();
        let mut error = [0 as c_char; 512];
        let result = psrc_apple_media_create(
            window,
            library.as_ptr(),
            library.len(),
            &settings,
            event,
            microphone,
            (&mut *callbacks as *mut Callbacks).cast(),
            &mut output,
            error.as_mut_ptr(),
            error.len(),
        );
        if result != 0 {
            let reason = CStr::from_ptr(error.as_ptr()).to_string_lossy();
            return Err(if reason.is_empty() {
                "Apple 媒体创建需要主线程、有效配置和硬件能力".into()
            } else {
                reason.into_owned()
            });
        }
        Ok(Self {
            handle: Mutex::new(NonNull::new(output).ok_or("Apple 媒体句柄缺失")?),
            callbacks,
        })
    }
    pub fn consume(&self, packet: Packet) {
        let handle = self.handle.lock().unwrap_or_else(|e| e.into_inner());
        let raw = PSRCMediaPacket::lease(packet);
        unsafe { psrc_apple_media_push(handle.as_ptr(), &raw) };
    }
    /// # Safety
    /// Tauri 主线程调用。
    pub unsafe fn configure(&self, settings: Settings) -> Result<(), String> {
        let handle = self.handle.lock().unwrap_or_else(|e| e.into_inner());
        if psrc_apple_media_configure(handle.as_ptr(), &settings) == 0 {
            Ok(())
        } else {
            Err("Apple 媒体配置无效、音视频模式需要重连或执行域错误".into())
        }
    }
    pub fn pause(&self, paused: bool) {
        let handle = self.handle.lock().unwrap_or_else(|e| e.into_inner());
        unsafe { psrc_apple_media_pause(handle.as_ptr(), paused.into()) };
        let mut feedback = self.callbacks.0.lock().unwrap_or_else(|e| e.into_inner());
        feedback.paused = paused;
        feedback.microphone.clear();
    }
    pub fn set_microphone_muted(&self, muted: bool) {
        let handle = self.handle.lock().unwrap_or_else(|e| e.into_inner());
        {
            let mut feedback = self.callbacks.0.lock().unwrap_or_else(|e| e.into_inner());
            feedback.microphone_muted = true;
            feedback.microphone.clear();
        }
        unsafe { psrc_apple_media_microphone(handle.as_ptr(), muted.into()) };
    }
    pub fn set_display_prohibited(&self, prohibited: bool) {
        let handle = self.handle.lock().unwrap_or_else(|e| e.into_inner());
        unsafe { psrc_apple_media_display(handle.as_ptr(), prohibited.into()) };
    }
    pub fn statistics(&self) -> Statistics {
        let handle = self.handle.lock().unwrap_or_else(|e| e.into_inner());
        let mut value = Statistics::default();
        unsafe { psrc_apple_media_statistics(handle.as_ptr(), &mut value) };
        value
    }
    pub fn take_events(&self) -> Vec<Event> {
        self.callbacks
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .events
            .drain(..)
            .collect()
    }
    pub fn take_microphone(&self) -> Vec<[f32; 480]> {
        self.callbacks
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .microphone
            .drain(..)
            .collect()
    }
    /// # Safety
    /// Tauri 主线程调用，先移除视图再等待媒体执行域结束。
    pub unsafe fn detach(&self) {
        let handle = self.handle.lock().unwrap_or_else(|e| e.into_inner());
        psrc_apple_media_detach(handle.as_ptr());
    }
}
impl Drop for AppleMedia {
    fn drop(&mut self) {
        let handle = self.handle.get_mut().unwrap_or_else(|e| e.into_inner());
        unsafe { psrc_apple_media_destroy(handle.as_ptr()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn feedback_pressure_keeps_latest_terminal_failure() {
        let mut callbacks = Callbacks(Mutex::new(Feedback::default()));
        let context = (&mut callbacks as *mut Callbacks).cast();
        for generation in 0..128 {
            unsafe {
                event(context, 4, generation, 0, std::ptr::null());
                event(context, 2, generation, 1, std::ptr::null());
                event(context, 3, generation, 0, std::ptr::null());
            }
        }
        let state = callbacks.0.lock().unwrap();
        assert!(state.events.len() <= 64);
        assert!(state.events.iter().any(|e| matches!(
            e,
            Event::Failed {
                generation: 127,
                ..
            }
        )));
    }
    #[test]
    fn captured_pcm_waits_for_unmute_ack_and_stops_during_pause() {
        let mut callbacks = Callbacks(Mutex::new(Feedback::default()));
        let context = (&mut callbacks as *mut Callbacks).cast();
        let pcm = [0.2; 480];
        unsafe {
            assert_eq!(microphone(context, pcm.as_ptr(), pcm.len()), -1);
            event(context, 5, 0, 0, std::ptr::null());
            for _ in 0..4 {
                assert_eq!(microphone(context, pcm.as_ptr(), pcm.len()), 0);
            }
            assert_eq!(callbacks.0.lock().unwrap().microphone.len(), 3);
            callbacks.0.lock().unwrap().paused = true;
            assert_eq!(microphone(context, pcm.as_ptr(), pcm.len()), -1);
            event(context, 5, 0, 1, std::ptr::null());
            assert!(callbacks.0.lock().unwrap().microphone.is_empty());
        }
    }
}
