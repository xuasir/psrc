//! 正式 AppKit 运行循环与媒体工作域的 C ABI 冒烟。
#[cfg(target_os = "macos")]
fn main() {
    use psrc_media::apple::{AppleMedia, Settings};
    use std::sync::Arc;
    extern "C" {
        fn psrc_apple_smoke_lifecycle(
            library: *const u8,
            length: usize,
            error: *mut std::ffi::c_char,
            capacity: usize,
        ) -> i32;
        fn psrc_apple_smoke_window() -> *mut std::ffi::c_void;
        fn psrc_apple_smoke_run();
        fn psrc_apple_smoke_finish();
        fn psrc_apple_smoke_close();
    }
    let library = include_bytes!(concat!(env!("OUT_DIR"), "/PSVideo.metallib"));
    let mut error = [0; 512];
    let result = unsafe {
        psrc_apple_smoke_lifecycle(
            library.as_ptr(),
            library.len(),
            error.as_mut_ptr(),
            error.len(),
        )
    };
    assert_eq!(result, 0, "{}", unsafe {
        std::ffi::CStr::from_ptr(error.as_ptr()).to_string_lossy()
    });
    struct Window;
    impl Drop for Window {
        fn drop(&mut self) {
            unsafe { psrc_apple_smoke_close() };
        }
    }
    unsafe {
        assert!(AppleMedia::create(
            std::ptr::null_mut(),
            Settings {
                sharpening: f64::NAN,
                ..Default::default()
            }
        )
        .is_err());
    }
    let window = unsafe { psrc_apple_smoke_window() };
    assert!(!window.is_null());
    let _window = Window;
    let media = Arc::new(
        unsafe {
            AppleMedia::create(
                window,
                Settings {
                    av_mode: 1,
                    preset: 3,
                    ..Default::default()
                },
            )
        }
        .expect("主线程创建正式 Apple 媒体后端"),
    );
    let consumer = Arc::clone(&media);
    unsafe {
        assert!(
            media.configure(Settings::default()).is_err(),
            "音视频模式切换需要重新建连"
        );
        media
            .configure(Settings {
                av_mode: 1,
                preset: 3,
                audio_buffer_ms: 40,
                voice_processing: 0,
                ..Default::default()
            })
            .unwrap();
    }
    let configured = media.statistics();
    media.configure_audio(0.5, true, None, None).unwrap();
    assert!(media.configure_audio(f64::NAN, false, None, None).is_err());
    assert!(media
        .configure_audio(1., false, Some("psrc-missing-device"), None)
        .is_err());
    assert_eq!(
        (
            configured.audio_buffer_ms,
            configured.voice_processing,
            configured.av_mode
        ),
        (40, 0, 1)
    );
    let worker = std::thread::spawn(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| validate(&consumer)));
        unsafe { psrc_apple_smoke_finish() };
        result
    });
    unsafe { psrc_apple_smoke_run() };
    let result = worker.join().expect("媒体工作域完成");
    unsafe { media.detach() };
    drop(media);
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
    println!("Apple 正式 ABI 冒烟通过：硬解/drawable、GPU 失败代次、音频输出/路由归属、配置切换及暂停退出。");
}

#[cfg(target_os = "macos")]
fn validate(media: &psrc_media::apple::AppleMedia) {
    use psrc_media::{
        apple::Event,
        packets::{Packet, VIDEO, VIDEO_CONFIG},
    };
    use serde_json::json;
    use std::time::{Duration, Instant};
    extern "C" {
        fn psrc_apple_smoke_resize();
    }
    let h264 = include_bytes!("../../../iosapp/PSRCTests/Fixtures/h264.h264").as_slice();
    let main10 = include_bytes!("../../../iosapp/PSRCTests/Fixtures/hdr.hevc").as_slice();
    let mut decoded = 0;
    for (generation, codec, data, pixel_format) in [
        (1, "h264", h264, u32::from_be_bytes(*b"420v")),
        (2, "hevcHdr", main10, u32::from_be_bytes(*b"x420")),
    ] {
        if generation == 2 {
            unsafe { psrc_apple_smoke_resize() };
        }
        media.consume(Packet::new(
            VIDEO_CONFIG,
            generation,
            json!({"profile":0,"codec":codec,"fps":30}),
            data.to_vec(),
        ));
        media.consume(Packet::new(
            VIDEO,
            generation,
            json!({"profile":0,"frame":1,"independent":true}),
            data.to_vec(),
        ));
        decoded += 1;
        let deadline = Instant::now() + Duration::from_secs(3);
        while media.statistics().presented < decoded && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        let stats = media.statistics();
        assert_eq!(stats.decoded, decoded, "{codec}: {:?}", media.take_events());
        assert_eq!(
            stats.presented,
            decoded,
            "{codec} 实际显示：{stats:?}，事件 {:?}",
            media.take_events()
        );
        assert_eq!((stats.width, stats.height), (128, 72));
        assert_eq!(stats.pixel_format, pixel_format);
        assert_eq!(stats.cpu_pixel_copies, 0);
        assert_eq!(stats.compressed_copies, decoded);
        assert!(
            stats.gpu_passes >= decoded * 3,
            "MetalFX 实际执行转换/缩放/呈现三通道：{stats:?}"
        );
        let deadline = Instant::now() + Duration::from_millis(100);
        while media.statistics().display_ticks == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        let stats = media.statistics();
        assert!(stats.display_ticks > 0, "原生呈现调度持续运行");
        assert!([1, 2].contains(&stats.cadence_source), "调度来源明确");
        media.take_events();
        // 重复/旧帧即使载荷损坏，也应在转换前丢弃并保留当前解码参考链。
        for frame in [1, 65535] {
            media.consume(Packet::new(
                VIDEO,
                generation,
                json!({"profile":0,"frame":frame,"independent":true}),
                vec![0],
            ));
        }
        assert!(media.take_events().is_empty());
        assert_eq!(media.statistics().compressed_copies, decoded);
        media.consume(Packet::new(
            VIDEO_CONFIG,
            generation,
            json!({"profile":0,"codec":codec,"fps":30}),
            data.to_vec(),
        ));
        media.consume(Packet::new(
            VIDEO,
            generation,
            json!({"profile":0,"frame":2,"independent":true}),
            data.to_vec(),
        ));
        decoded += 1;
        let deadline = Instant::now() + Duration::from_secs(3);
        while media.statistics().presented < decoded && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(media.statistics().decoded, decoded);
        assert_eq!(media.statistics().presented, decoded);
        assert_eq!(media.statistics().compressed_copies, decoded);
        assert!(media.take_events().is_empty());
        for frame in 3..=5 {
            media.consume(Packet::new(
                VIDEO,
                generation,
                json!({"profile":0,"frame":frame,"independent":true}),
                vec![0],
            ));
        }
        let events = media.take_events();
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, Event::Failed { generation: g, .. } if *g == generation))
                .count(),
            1
        );
        assert!(events.iter().any(
            |e| matches!(e, Event::DecoderRejected { generation: g, .. } if *g == generation)
        ));
        media.pause(true);
        media.pause(false);
    }
}
#[cfg(not(target_os = "macos"))]
fn main() {}
