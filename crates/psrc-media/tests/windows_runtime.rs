//! Windows 显式冒烟：真实 HWND、MFT、GPU 呈现反馈、WASAPI 与退出。
#[cfg(target_os = "windows")]
fn main() {
    use psrc_media::windows::{AwakeGuard, Settings, WindowsMedia};
    use std::{sync::Arc, time::Duration};
    use windows::{
        core::w,
        Win32::{
            Foundation::*, System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*,
        },
    };
    unsafe {
        drop(AwakeGuard::new().expect("申请并释放 Windows 系统/显示电源请求"));
        let instance = HINSTANCE(GetModuleHandleW(None).unwrap().0);
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: w!("PSRCWindowsMediaSmoke"),
            ..Default::default()
        };
        assert_ne!(RegisterClassW(&class), 0);
        let window = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class.lpszClassName,
            w!("PSRC Windows 原生媒体验收"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            640,
            400,
            None,
            None,
            Some(instance),
            None,
        )
        .unwrap();
        struct Window(HWND);
        impl Drop for Window {
            fn drop(&mut self) {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
        let _window = Window(window);
        assert!(WindowsMedia::create(
            window.0,
            Settings {
                volume: f64::NAN,
                ..Default::default()
            }
        )
        .is_err());
        let media = Arc::new(
            WindowsMedia::create(window.0, Settings::default())
                .expect("创建真实 Windows 媒体执行域"),
        );
        let consumer = media.clone();
        let worker = std::thread::spawn(move || {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| validate(&consumer)))
        });
        while !worker.is_finished() {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let result = worker.join().unwrap();
        media.detach();
        drop(media);
        if let Err(error) = result {
            std::panic::resume_unwind(error);
        }
    }
    println!(
        "Windows 冒烟通过：H.264/HEVC/Main10、HDR/SDR GPU 呈现、WASAPI 输出/真实采集及 40 字节上行、配置/代次/暂停退出。"
    );
}

#[cfg(target_os = "windows")]
fn validate(media: &psrc_media::windows::WindowsMedia) {
    use psrc_media::{diagnostics::Event, packets::*, windows::Settings};
    use serde_json::json;
    use std::time::{Duration, Instant};
    let h264 = include_bytes!("../../../iosapp/PSRCTests/Fixtures/h264.h264").as_slice();
    let hevc = include_bytes!("hevc-sdr.hevc").as_slice();
    let hdr = include_bytes!("../../../iosapp/PSRCTests/Fixtures/hdr.hevc").as_slice();
    for (generation, codec, data) in [(1, "h264", h264), (2, "hevc", hevc), (3, "hevcHdr", hdr)] {
        let baseline = media.statistics();
        let (header, frame) = split_annex_b(data, codec != "h264");
        media.consume(Packet::new(
            VIDEO_CONFIG,
            generation,
            json!({"profile":0,"codec":codec,"fps":30,"width":128,"height":72}),
            header,
        ));
        media.consume(Packet::new(
            AUDIO_CONFIG,
            generation,
            json!({"channels":2,"rate":48000}),
            Vec::new(),
        ));
        for index in 0..8 {
            media.consume(Packet::new(
                VIDEO,
                generation,
                json!({"profile":0,"frame":index,"independent":true}),
                frame.clone(),
            ));
            media.consume(Packet::new(
                AUDIO,
                generation,
                json!({}),
                vec![0; 480 * 2 * 4],
            ));
            std::thread::sleep(Duration::from_millis(20));
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let statistics = media.statistics();
            if statistics.generation == generation
                && statistics.presented > baseline.presented
                && statistics.audio_played_frames > baseline.audio_played_frames
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "{codec} 真实呈现/音频超时：{statistics:?}，{:?}",
                media.take_events()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        let statistics = media.statistics();
        assert_eq!((statistics.width, statistics.height), (128, 72));
        assert_eq!(statistics.cpu_pixel_copies, 0);
        assert_eq!(statistics.rejected, 0, "{:?}", media.take_events());
        assert!(
            statistics.decoded > 0 && statistics.submitted > 0 && statistics.compressed_copies > 0
        );
        assert!(media
            .take_events()
            .iter()
            .any(|event| matches!(event, Event::Presented(source) if *source == generation)));
        if codec == "hevcHdr" {
            assert_eq!(
                statistics.pixel_format,
                windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_P010.0 as u32
            );
            media
                .configure(Settings {
                    force_sdr: true,
                    ..Default::default()
                })
                .unwrap();
            for index in 8..12 {
                media.consume(Packet::new(
                    VIDEO,
                    generation,
                    json!({"profile":0,"frame":index,"independent":true}),
                    frame.clone(),
                ));
                std::thread::sleep(Duration::from_millis(20));
            }
            let deadline = Instant::now() + Duration::from_secs(3);
            while media.statistics().presented <= statistics.presented {
                assert!(Instant::now() < deadline, "HDR → SDR 实际呈现超时");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        media
            .configure(Settings {
                aspect: 1,
                preset: 2,
                audio_muted: true,
                ..Default::default()
            })
            .unwrap();
        assert!(media
            .configure(Settings {
                av_mode: 1,
                ..Default::default()
            })
            .is_err());
        media.pause(true);
        std::thread::sleep(Duration::from_millis(30));
        let baseline = media.statistics().decoded;
        media.consume(Packet::new(
            VIDEO,
            generation,
            json!({"profile":0,"frame":42,"independent":true}),
            frame.clone(),
        ));
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(media.statistics().decoded, baseline);
        media.pause(false);
    }
    // 老代次包必须在新代次中被拒绝。
    media.consume(Packet::new(
        VIDEO,
        1,
        json!({"profile":0,"frame":43,"independent":true}),
        vec![1],
    ));
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(media.statistics().generation, 3);
    assert!(media.statistics().stale > 0);
    validate_recovery(media, hdr);
    validate_microphone(media);
}

#[cfg(target_os = "windows")]
fn validate_recovery(media: &psrc_media::windows::WindowsMedia, hdr: &[u8]) {
    use psrc_media::{diagnostics::Event, packets::*, windows::SmokeFault};
    use serde_json::json;
    use std::time::{Duration, Instant};
    let (_, frame) = split_annex_b(hdr, true);
    for fault in [
        SmokeFault::GpuRemoved,
        SmokeFault::OutputInvalidated,
        SmokeFault::DefaultOutputChanged,
        SmokeFault::OutputRemoved,
    ] {
        let baseline = media.statistics();
        media.inject_fault(fault);
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut index = 200;
        loop {
            media.consume(Packet::new(
                VIDEO,
                3,
                json!({"profile":0,"frame":index,"independent":true}),
                frame.clone(),
            ));
            media.consume(Packet::new(AUDIO, 3, json!({}), vec![0; 480 * 2 * 4]));
            std::thread::sleep(Duration::from_millis(20));
            index += 1;
            let statistics = media.statistics();
            let rebuilt = match fault {
                SmokeFault::GpuRemoved => statistics.rejected > baseline.rejected,
                _ => statistics.audio_epoch > baseline.audio_epoch,
            };
            if rebuilt
                && statistics.presented > baseline.presented
                && statistics.audio_played_frames > baseline.audio_played_frames
            {
                break;
            }
            let events = media.take_events();
            assert!(
                !events
                    .iter()
                    .any(|event| matches!(event, Event::Failed { .. })),
                "设备恢复终结了播放：{events:?}"
            );
            assert!(
                Instant::now() < deadline,
                "设备恢复后实际呈现/播放超时：{statistics:?}，{events:?}"
            );
        }
        assert_eq!(media.statistics().generation, 3);
        assert_eq!(media.statistics().cpu_pixel_copies, 0);
    }
}

#[cfg(target_os = "windows")]
fn split_annex_b(data: &[u8], hevc: bool) -> (Vec<u8>, Vec<u8>) {
    let mut starts = Vec::new();
    let mut offset = 0;
    while offset + 3 < data.len() {
        let prefix = if data[offset..].starts_with(&[0, 0, 0, 1]) {
            4
        } else if data[offset..].starts_with(&[0, 0, 1]) {
            3
        } else {
            offset += 1;
            continue;
        };
        starts.push((offset, prefix));
        offset += prefix;
    }
    let mut header = Vec::new();
    let mut frame = Vec::new();
    for (index, &(start, prefix)) in starts.iter().enumerate() {
        let end = starts.get(index + 1).map_or(data.len(), |s| s.0);
        let kind = if hevc {
            (data[start + prefix] >> 1) & 63
        } else {
            data[start + prefix] & 31
        };
        let parameter_set = if hevc {
            matches!(kind, 32..=34)
        } else {
            matches!(kind, 7 | 8)
        };
        if parameter_set {
            header.extend_from_slice(&data[start..end]);
        } else {
            frame.extend_from_slice(&data[start..end]);
        }
    }
    assert!(!header.is_empty() && !frame.is_empty());
    (header, frame)
}

#[cfg(not(target_os = "windows"))]
fn main() {
    panic!("此冒烟需要 Windows 10/11、GPU 驱动及系统 HEVC 解码扩展");
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn window_proc(
    window: windows::Win32::Foundation::HWND,
    message: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    windows::Win32::UI::WindowsAndMessaging::DefWindowProcW(window, message, wparam, lparam)
}

#[cfg(target_os = "windows")]
fn validate_microphone(media: &psrc_media::windows::WindowsMedia) {
    use psrc_media::{
        audio::MicrophoneEncoder,
        diagnostics::Event,
        windows::{Settings, SmokeFault},
    };
    use std::time::{Duration, Instant};
    let devices = psrc_media::windows::audio_devices().unwrap();
    assert!(
        devices.iter().any(|device| device.input),
        "真实麦克风设备需可用"
    );
    let wait_pcm = || {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let samples = media.take_microphone();
            if let Some(frame) = samples.first() {
                return *frame;
            }
            let events = media.take_events();
            assert!(
                !events
                    .iter()
                    .any(|event| matches!(event, Event::MicrophoneMuted(true))),
                "Windows 采集失败，检查系统麦克风权限：{events:?}"
            );
            assert!(Instant::now() < deadline, "真实麦克风 PCM 超时：{events:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    media.take_events();
    media.set_microphone_muted(false);
    let pcm = wait_pcm();
    assert!(pcm
        .iter()
        .all(|sample| sample.is_finite() && (-1.0..=1.).contains(sample)));
    assert_eq!(
        MicrophoneEncoder::new()
            .unwrap()
            .encode(&pcm)
            .unwrap()
            .len(),
        40
    );
    media.take_microphone();
    media.inject_fault(SmokeFault::InputInvalidated);
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let events = media.take_events();
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, Event::MicrophoneMuted(true))),
            "输入恢复意外静音：{events:?}"
        );
        if events.iter().any(
            |event| matches!(event, Event::Warning(message) if message.contains("正在恢复采集")),
        ) {
            break;
        }
        assert!(Instant::now() < deadline, "输入设备故障注入超时");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(media.take_microphone().is_empty());
    wait_pcm();
    // 系统默认输入通知通过正式 COM 回调交给媒体线程，显式静音意图保持。
    let revision = media.microphone_revision();
    media.inject_fault(SmokeFault::DefaultInputChanged);
    wait_input_change(media, revision);
    wait_pcm();
    media.pause(true);
    std::thread::sleep(Duration::from_millis(30));
    assert!(media.take_microphone().is_empty());
    media.pause(false);
    wait_pcm();
    media.take_events();
    media
        .configure(Settings {
            input_device_id: Some("psrc-smoke-missing-device".into()),
            ..Default::default()
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while !media
        .take_events()
        .iter()
        .any(|event| matches!(event, Event::MicrophoneMuted(true)))
    {
        assert!(
            Instant::now() < deadline,
            "失效输入设备应回传静音并保留播放"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(media.take_microphone().is_empty());
    media.configure(Settings::default()).unwrap();
    media.set_microphone_muted(false);
    wait_pcm();
    media.take_events();
    media.set_microphone_muted(true);
    let revision = media.microphone_revision();
    media.inject_fault(SmokeFault::DefaultInputChanged);
    wait_input_change(media, revision);
    assert!(media.take_microphone().is_empty());
    assert!(!media
        .take_events()
        .iter()
        .any(|event| matches!(event, Event::MicrophoneMuted(false))));
}

#[cfg(target_os = "windows")]
fn wait_input_change(media: &psrc_media::windows::WindowsMedia, revision: u64) {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(3);
    while media.microphone_revision() == revision {
        assert!(Instant::now() < deadline, "系统输入通知应推进采集修订号");
        std::thread::sleep(Duration::from_millis(5));
    }
}
