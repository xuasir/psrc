use psengine_takion::{device::*, input::*, microphone::*, TakionError, TakionVersion as V};
use std::time::{Duration, Instant};
fn hex(s: &str) -> Vec<u8> {
    s.as_bytes()
        .chunks_exact(2)
        .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap())
        .collect()
}
#[test]
fn reference_state_button_touch_bytes() {
    let v: serde_json::Value = serde_json::from_str(include_str!("vectors/input.json")).unwrap();
    let states = [
        InputState::default(),
        InputState {
            gyro: [-30., 30., 15.],
            accel: [-5., 5., 2.5],
            orientation: [-1., 0., 0., 0.],
            sticks: [-32768, 32767, 1234, -1234],
            ..Default::default()
        },
        InputState {
            gyro: [1.2, -3.4, 5.6],
            accel: [0.25, -0.5, 0.75],
            orientation: [0.5; 4],
            ..Default::default()
        },
        InputState {
            accel: [0.; 3],
            orientation: [0.1, -0.2, 0.3, -0.92736185],
            ..Default::default()
        },
    ];
    for (state, c) in states.iter().zip(v["states"].as_array().unwrap()) {
        for (version, key) in [(V::Ps4, "ps4"), (V::Ps5, "ps5")] {
            let b = state.encode(version).unwrap();
            assert_eq!(b, hex(c[key].as_str().unwrap()));
            let decoded = InputState::decode(version, &b).unwrap();
            assert_eq!(decoded.sticks, state.sticks);
            for i in 0..4 {
                assert!((decoded.orientation[i] - state.orientation[i]).abs() < 0.007);
            }
        }
    }
    for (i, c) in v["buttons"].as_array().unwrap().iter().enumerate() {
        for j in 0..2 {
            let e = HistoryEvent::Button {
                index: i as u8,
                value: if j == 0 { 0 } else { 255 },
            };
            assert_eq!(e.encode().unwrap(), hex(c[j].as_str().unwrap()));
            assert_eq!(HistoryEvent::decode_all(&e.encode().unwrap()).unwrap(), [e]);
        }
    }
    for i in 0..2 {
        let e = HistoryEvent::Touch {
            down: i == 1,
            touch: Touch {
                id: 127,
                x: 1920,
                y: 942,
            },
        };
        assert_eq!(e.encode().unwrap(), hex(v["touches"][i].as_str().unwrap()));
        assert_eq!(HistoryEvent::decode_all(&e.encode().unwrap()).unwrap(), [e]);
    }
}
#[test]
fn scheduler_preserves_pulse_history_order_and_commit() {
    let now = Instant::now();
    let mut s = InputScheduler::new(V::Ps5, 2).unwrap();
    let initial = s.next(now).unwrap().unwrap();
    s.commit(&initial, now).unwrap();
    let down = InputState {
        buttons: 1,
        ..Default::default()
    };
    s.update(down.clone()).unwrap();
    s.update(InputState::default()).unwrap();
    assert!(matches!(
        s.update(down.clone()),
        Err(TakionError::Backpressure)
    ));
    let a = s.next(now).unwrap().unwrap();
    assert_eq!(a.payload, [0x80, 0x88, 255]);
    assert_eq!(s.next(now).unwrap(), Some(a.clone()));
    s.commit(&a, now).unwrap();
    let b = s.next(now).unwrap().unwrap();
    assert_eq!(b.sequence, 1);
    assert_eq!(b.payload, [0x80, 0x88, 0, 0x80, 0x88, 255]);
    s.commit(&b, now).unwrap();
    assert!(s.next(now + Duration::from_millis(7)).unwrap().is_none());
    assert!(s.next(now + Duration::from_millis(199)).unwrap().is_none());
    assert_eq!(
        s.next(now + Duration::from_millis(200))
            .unwrap()
            .unwrap()
            .sequence,
        1
    );
}
#[test]
fn maximal_transition_chunks_and_touch_replacement_preserve_edges() {
    let now = Instant::now();
    let old = InputState {
        touches: [Some(Touch { id: 1, x: 5, y: 6 }), None],
        ..Default::default()
    };
    let new = InputState {
        buttons: u16::MAX,
        triggers: [255; 2],
        touches: [
            Some(Touch { id: 2, x: 7, y: 8 }),
            Some(Touch { id: 3, x: 9, y: 10 }),
        ],
        ..Default::default()
    };
    let events = transitions(&old, &new).unwrap();
    assert_eq!(events.len(), 21);
    assert!(matches!(
        events[18],
        HistoryEvent::Touch { down: false, .. }
    ));
    assert!(matches!(events[19], HistoryEvent::Touch { down: true, .. }));
    let mut s = InputScheduler::new(V::Ps4, 32).unwrap();
    s.update(old).unwrap();
    s.update(new).unwrap();
    let mut all = Vec::new();
    while let Some(p) = s.next(now).unwrap() {
        if p.state {
            break;
        }
        let e = HistoryEvent::decode_all(&p.payload).unwrap();
        assert!(e.len() <= 16);
        all.extend(e);
        s.commit(&p, now).unwrap();
    }
    for e in events {
        assert!(all.contains(&e));
    }
}
#[test]
fn invalid_input_is_atomic_and_quantization_is_clamped() {
    let now = Instant::now();
    let mut s = InputScheduler::new(V::Ps4, 4).unwrap();
    let mut bad = InputState {
        gyro: [f32::NAN, 0., 0.],
        ..Default::default()
    };
    assert!(s.update(bad.clone()).is_err());
    assert_eq!(
        s.next(now).unwrap().unwrap().payload,
        InputState::default().encode(V::Ps4).unwrap()
    );
    bad.gyro = [-100., 100., 0.];
    let b = bad.encode(V::Ps4).unwrap();
    assert_eq!(&b[1..5], &[0, 0, 255, 255]);
    bad.touches = [Some(Touch { id: 1, x: 0, y: 0 }); 2];
    assert!(bad.validate().is_err());
    assert!(HistoryEvent::decode_all(&[0xd0, 1, 2]).is_err());
}
#[test]
fn device_fields_and_unknown_tail_are_preserved() {
    assert_eq!(
        DeviceFeedback::parse(7, &[9, 10, 11, 12]).unwrap(),
        Some(DeviceFeedback::Rumble {
            unknown: 9,
            left: 10,
            right: 11,
            tail: vec![12]
        })
    );
    let b: Vec<_> = (0..28).collect();
    let Some(DeviceFeedback::Trigger {
        left, right, raw, ..
    }) = DeviceFeedback::parse(11, &b).unwrap()
    else {
        panic!()
    };
    assert_eq!(left, b[5..15]);
    assert_eq!(right, b[15..25]);
    assert_eq!(raw, b);
    for size in [17, 25] {
        let b: Vec<_> = (0..size).collect();
        let Some(DeviceFeedback::Pad(p)) = DeviceFeedback::parse(9, &b).unwrap() else {
            panic!()
        };
        let o = if size == 25 { 8 } else { 0 };
        assert_eq!(p.led, [o + 1, o + 2, o + 3]);
        assert_eq!(p.haptic_intensity, o + 12);
        assert_eq!(p.sequence, if size == 25 { Some(1) } else { None });
        assert!(p.motion_reset);
    }
    assert!(DeviceFeedback::parse(9, &[0; 18]).is_err());
    assert_eq!(DeviceFeedback::parse(99, &[1]).unwrap(), None);
}
#[test]
fn microphone_warmup_history_and_wire_headers() {
    let mut s = MicrophoneSender::default();
    assert!(s.prepare([1; 40]).is_none());
    assert!(s.prepare([2; 40]).is_none());
    let p = s.prepare([3; 40]).unwrap();
    assert_eq!(&p.payload[..40], &[3; 40]);
    assert_eq!(&p.payload[40..80], &[1; 40]);
    assert_eq!(&p.payload[80..], &[2; 40]);
    let retry = s.prepare([3; 40]).unwrap();
    assert_eq!(p.payload, retry.payload);
    for (v, offset) in [(V::Ps4, 19), (V::Ps5, 20)] {
        let b = p.encode(v, 0x12345678).unwrap();
        assert_eq!(b.len(), offset + 120);
        assert_eq!(&b[..10], &[3, 0, 0, 0, 1, 0, 2, 0x28, 0x21, 5]);
        assert_eq!(&b[14..18], &[0x12, 0x34, 0x56, 0x78]);
    }
    s.commit(&p).unwrap();
    let next = s.prepare([4; 40]).unwrap();
    assert_eq!(next.index, 1);
    assert_eq!(&next.payload[40..80], &[2; 40]);
    assert_eq!(&next.payload[80..], &[3; 40]);
    s.reset();
    assert!(s.prepare([5; 40]).is_none());
}
