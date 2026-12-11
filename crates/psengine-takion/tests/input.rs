use psengine_crypto::{MediaCipher, MediaDirection};
use psengine_takion::{
    device::*, input::*, microphone::*, security::PacketSecurity, wire::feedback_packet,
    TakionError, TakionVersion as V,
};
use std::time::{Duration, Instant};
fn hex(s: &str) -> Vec<u8> {
    s.as_bytes()
        .chunks_exact(2)
        .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap())
        .collect()
}
fn capture_keys() -> PacketSecurity {
    let mut security = PacketSecurity::default();
    security
        .install(
            MediaCipher::new(MediaDirection::ClientToHost, &[0; 16], &[1; 32]),
            MediaCipher::new(MediaDirection::HostToClient, &[0; 16], &[1; 32]),
        )
        .unwrap();
    security
}
#[test]
fn touch_click_sequence_matches_each_encrypted_example_datagram() {
    let captures: serde_json::Value =
        serde_json::from_str(include_str!("vectors/input.json")).unwrap();
    let now = Instant::now();
    let mut scheduler = InputScheduler::new(V::Ps5, 8).unwrap();
    scheduler
        .update(InputState {
            buttons: 1 << 14,
            touches: [
                Some(Touch {
                    id: 0,
                    x: 16,
                    y: 32,
                }),
                None,
            ],
            ..Default::default()
        })
        .unwrap();
    scheduler.update(InputState::default()).unwrap();
    let mut security = capture_keys();
    for expected in captures["touch_click_capture"]["wire"].as_array().unwrap() {
        let packet = scheduler.next(now).unwrap().unwrap();
        let pos = security.reserve(packet.payload.len() + 16).unwrap();
        let mut bytes =
            feedback_packet(packet.state, packet.sequence, pos, &packet.payload).unwrap();
        let end = bytes.len();
        security.seal(&mut bytes, pos, Some(12..end)).unwrap();
        assert_eq!(bytes, hex(expected.as_str().unwrap()));
        scheduler.commit(&packet, now).unwrap();
    }
    assert!(scheduler.next(now).unwrap().unwrap().state);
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
    for ms in [20, 50, 100, 200] {
        assert!(s
            .next(now + Duration::from_millis(ms - 1))
            .unwrap()
            .is_none());
        let due = now + Duration::from_millis(ms);
        assert_eq!(s.next(due).unwrap().as_ref(), Some(&b));
        s.commit(&b, due).unwrap();
    }
    let due = now + Duration::from_millis(200);
    let state = s.next(due).unwrap().unwrap();
    assert!(state.state);
    assert_eq!(state.sequence, 1);
    s.commit(&state, due).unwrap();
    assert!(s.next(due + Duration::from_millis(199)).unwrap().is_none());
}
#[test]
fn maximal_transition_and_touch_replacement_number_every_edge() {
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
    assert!(matches!(events[0], HistoryEvent::Touch { down: false, .. }));
    assert!(matches!(events[1], HistoryEvent::Touch { down: true, .. }));
    let mut s = InputScheduler::new(V::Ps4, 32).unwrap();
    s.update(old).unwrap();
    s.update(new).unwrap();
    let mut all = Vec::new();
    while let Some(p) = s.next(now).unwrap() {
        if p.state {
            break;
        }
        let e = HistoryEvent::decode_all(&p.payload).unwrap();
        assert_eq!(usize::from(p.sequence), all.len());
        all.push(e[0].clone());
        assert!(e.iter().eq(all.iter().rev().take(9)));
        s.commit(&p, now).unwrap();
    }
    assert_eq!(all[1..], events);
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
fn microphone_first_four_datagrams_match_example_redundancy_and_gmac() {
    let captures: serde_json::Value =
        serde_json::from_str(include_str!("vectors/audio-contract.json")).unwrap();
    for (version, name, offset) in [(V::Ps4, "PS4", 19), (V::Ps5, "PS5", 20)] {
        let mut sender = MicrophoneSender::default();
        let mut security = capture_keys();
        for (i, units) in [[1, 1, 1], [2, 1, 1], [3, 1, 2], [4, 2, 3]]
            .iter()
            .enumerate()
        {
            let packet = sender.prepare([units[0]; 40]).unwrap();
            assert_eq!(packet.index as usize, i);
            assert_eq!(
                packet.payload,
                sender.prepare([units[0]; 40]).unwrap().payload
            );
            for (unit, expected) in packet.payload.chunks_exact(40).zip(units) {
                assert_eq!(unit, &[*expected; 40]);
            }
            let pos = security.reserve(packet.payload.len() + 16).unwrap();
            let mut bytes = packet.encode(version, pos).unwrap();
            let end = bytes.len();
            security.seal(&mut bytes, pos, Some(offset..end)).unwrap();
            let expected = &captures["microphone_capture"]["four_unit_headers"][name][i];
            assert_eq!(bytes[..offset], hex(expected.as_str().unwrap()));
            sender.commit(&packet).unwrap();
            assert!(sender.commit(&packet).is_err());
        }
        sender.reset();
        let first = sender.prepare([5; 40]).unwrap();
        assert_eq!(first.index, 0);
        assert_eq!(first.payload, [5; 120]);
    }
}
