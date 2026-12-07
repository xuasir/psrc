use super::*;

#[test]
fn gain_is_applied_once_and_invalid_samples_are_sanitized() {
    let mut processor = MicrophoneProcessor::default();
    let now = Instant::now();
    assert_eq!(
        processor.process(&[0.2; FRAME], 1.5, now).unwrap(),
        [0.3; FRAME]
    );
    assert_eq!(
        processor.process(&[0.9; FRAME], 2., now).unwrap(),
        [1.; FRAME]
    );
    assert_eq!(
        processor.process(&[f32::NAN; FRAME], 1., now).unwrap(),
        [0.; FRAME]
    );
    assert_eq!(
        processor.process(&[0.5; FRAME], 0., now).unwrap(),
        [0.; FRAME]
    );
    assert!(processor.process(&[0.; FRAME], f32::INFINITY, now).is_err());
}

#[test]
fn real_dsp_reduces_delayed_echo_and_preserves_ten_ms_frames() {
    let mut processor = MicrophoneProcessor::default();
    processor.configure(true).unwrap();
    let start = Instant::now();
    let mut seed = 12345u32;
    let mut delayed = VecDeque::from([0.; 240]);
    let mut input_energy = 0.;
    let mut output_energy = 0.;
    for index in 0..400 {
        let at = start + FRAME_TIME * index;
        let playback: [f32; FRAME] = std::array::from_fn(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            ((seed >> 8) as f32 / 16777216. - 0.5) * 0.3
        });
        let input: [f32; FRAME] = std::array::from_fn(|i| {
            delayed.push_back(playback[i]);
            delayed.pop_front().unwrap() * 0.6
        });
        // 使用实际 AEC/预处理库，固定参考时序，验证 5ms 声学延迟的回声。
        let data: Vec<_> = playback
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect();
        processor
            .playback(&data, 1, 48000, 1., at, Duration::ZERO)
            .unwrap();
        let output = processor.process(&input, 1., at).unwrap();
        assert!(output
            .iter()
            .all(|sample| sample.is_finite() && sample.abs() <= 1.));
        if index >= 350 {
            input_energy += input.iter().map(|v| v * v).sum::<f32>();
            output_energy += output.iter().map(|v| v * v).sum::<f32>();
        }
    }
    assert!(
        output_energy < input_energy * 0.25,
        "input={input_energy} output={output_energy}"
    );
    assert_eq!(
        crate::audio::MicrophoneEncoder::new()
            .unwrap()
            .encode(&[0.; FRAME])
            .unwrap()
            .len(),
        40
    );
}

#[test]
fn playback_is_bounded_and_reset_releases_old_source_history() {
    let mut processor = MicrophoneProcessor::default();
    processor.configure(true).unwrap();
    let now = Instant::now();
    let pcm = 0.2f32.to_le_bytes().repeat(4801);
    for _ in 0..20 {
        processor
            .playback(&pcm[..4800 * 4], 1, 48000, 1., now, Duration::ZERO)
            .unwrap();
    }
    assert!(processor.reference.len() <= REFERENCE_LIMIT);
    processor.reset();
    assert!(
        processor.dsp.is_none() && processor.reference.is_empty() && processor.converter.is_none()
    );
    assert_eq!(
        processor.process(&[0.2; FRAME], 1., now).unwrap(),
        [0.2; FRAME]
    );
    processor.configure(true).unwrap();
    assert!(processor
        .playback(&[0; 3], 1, 48000, 1., now, Duration::ZERO)
        .is_err());
}
