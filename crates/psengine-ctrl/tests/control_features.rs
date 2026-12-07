mod support;
use app_core::RemotePlayProtocolProfile as Profile;
use psengine_ctrl::*;
use std::{io::Write, sync::mpsc, time::Duration};
use support::*;

fn fixtures() -> serde_json::Value {
    serde_json::from_str(include_str!("vectors/control-features.json")).unwrap()
}
fn hex(value: &str) -> Vec<u8> {
    (0..value.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&value[i..i + 2], 16).unwrap())
        .collect()
}
fn outgoing(name: &str) -> (u16, Vec<u8>) {
    let fixture = fixtures();
    let row = fixture["outgoing"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == name)
        .unwrap();
    (
        row["kind"].as_u64().unwrap() as u16,
        hex(row["payloadHex"].as_str().unwrap()),
    )
}
fn incoming(name: &str) -> Vec<u8> {
    hex(fixtures()["incoming"]["keyboardInputs"][name]
        .as_str()
        .unwrap())
}
fn state() -> ControlProtocolState {
    ControlProtocolState::new(
        Profile::Ps5V1,
        ControlSessionOptions::default(),
        Some(2),
        false,
    )
}

#[test]
fn feature_commands_match_all_reference_runtime_vectors() {
    let mut state = state();
    let initial = state.initial_messages();
    for (message, name) in initial.iter().zip([
        "dualsense",
        "controller",
        "keyboard",
        "keyboardToggle",
        "mic1",
        "mic2",
        "display",
    ]) {
        assert_eq!((message.kind, message.payload.clone()), outgoing(name));
    }
    assert_eq!(initial.len(), 7);
    state.receive(0x21, &incoming("open")).unwrap();
    for (command, name) in [
        (ControlCommand::GoHome, "home"),
        (ControlCommand::ConnectMicrophone, "micConnect"),
        (ControlCommand::SetMicrophoneMuted(true), "micMuted"),
        (ControlCommand::SetMicrophoneMuted(false), "micUnmuted"),
        (ControlCommand::Standby, "standby"),
        (ControlCommand::SetKeyboardText(String::new()), "emptyText"),
        (
            ControlCommand::SetKeyboardText("你好 PS5".into()),
            "unicodeText",
        ),
        (ControlCommand::CloseKeyboard { accept: true }, "accept"),
        (ControlCommand::CloseKeyboard { accept: false }, "reject"),
    ] {
        let (messages, _) = state.command(&command).unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(
            (messages[0].kind, messages[0].payload.clone()),
            outgoing(name)
        );
    }
}

#[test]
fn keyboard_and_display_notifications_match_reference_callbacks() {
    let mut state = state();
    let fixture = fixtures();
    let display = fixture["incoming"]["displayInputs"].as_array().unwrap();
    let mut events = Vec::new();
    for (i, payload) in display.iter().enumerate() {
        if let Some(ControlEvent::DisplayProhibited(value)) = state
            .receive(
                if matches!(i, 0 | 2 | 4) { 1 } else { 0x16 },
                &hex(payload.as_str().unwrap()),
            )
            .unwrap()
        {
            events.push(value);
        }
    }
    assert_eq!(
        serde_json::to_value(events).unwrap(),
        fixture["incoming"]["displayEvents"]
    );
    for (kind, name, index) in [(0x21, "open", 0), (0x24, "change", 1), (0x22, "close", 2)] {
        let event = state.receive(kind, &incoming(name)).unwrap().unwrap();
        let text = match event {
            ControlEvent::KeyboardOpened { text } => text,
            ControlEvent::KeyboardTextChanged { counter: 2, text } => text,
            ControlEvent::KeyboardClosed => String::new(),
            _ => panic!("unexpected notification"),
        };
        assert_eq!(
            text.as_bytes(),
            hex(fixture["incoming"]["keyboardEvents"][index]["textHex"]
                .as_str()
                .unwrap())
        );
    }
    assert!(!state.context().keyboard.open);
    assert!(state.context().keyboard.text.is_empty());
    assert_eq!(
        state.receive(0x34, b"extension").unwrap(),
        Some(ControlEvent::StreamSwitchAcknowledged)
    );
    assert!(state.receive(0x34, &[]).unwrap().is_none());
}

#[test]
fn text_limits_and_corrupt_notifications_preserve_state() {
    let mut state = state();
    assert!(state
        .command(&ControlCommand::SetKeyboardText("text".into()))
        .is_err());
    state.receive(0x21, &incoming("open")).unwrap();
    let before = state.context().clone();
    for (kind, payload) in [
        (0x21, vec![0; 31]),
        (0x24, vec![0; 39]),
        (1, vec![]),
        (0x16, vec![1]),
        (0x21, {
            let mut p = vec![0; 33];
            p[31] = 1;
            p[32] = 255;
            p
        }),
        (0x21, {
            let mut p = vec![0; 33];
            p[31] = 1;
            p
        }),
        (0x24, {
            let mut p = vec![0; 40];
            p[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
            p
        }),
    ] {
        assert!(state.receive(kind, &payload).is_err());
        assert_eq!(state.context(), &before);
    }
    let text = "a".repeat(CONTROL_KEYBOARD_MAX_TEXT);
    let (messages, _) = state
        .command(&ControlCommand::SetKeyboardText(text))
        .unwrap();
    assert_eq!(messages[0].payload.len(), CONTROL_FRAME_MAX_PAYLOAD);
    assert!(state
        .command(&ControlCommand::SetKeyboardText(
            "a".repeat(CONTROL_KEYBOARD_MAX_TEXT + 1)
        ))
        .is_err());
    state
        .command(&ControlCommand::SetKeyboardEnabled(false))
        .unwrap();
    assert!(state
        .command(&ControlCommand::SetKeyboardText("text".into()))
        .is_err());
}

#[test]
fn encrypted_worker_delivers_features_commands_and_persistent_context() {
    let profile = Profile::Ps5V1;
    let listener = listener();
    let port = listener.local_addr().unwrap().port();
    let (release, released) = mpsc::channel();
    let peer = std::thread::spawn(move || {
        let mut peer =
            Peer::handshake_with_codec(&listener, profile, [0; 16], ControlVideoCodec::HevcHdr);
        let mut bytes = peer.response(profile);
        bytes.extend(peer.frame(0x33, b"JABCDEFGHIJKLMNOPQRSTUVWX"));
        peer.stream.write_all(&bytes).unwrap();
        for name in [
            "dualsense",
            "controller",
            "keyboard",
            "keyboardToggle",
            "mic1",
            "mic2",
            "display",
        ] {
            assert_eq!(peer.read_frame(), outgoing(name));
        }
        let mut bytes = peer.frame(0x21, &incoming("open"));
        bytes.extend(peer.frame(1, &[1]));
        bytes.extend(peer.frame(0x16, &[0, 0]));
        bytes.extend(peer.frame(0x34, b"ACK"));
        bytes.extend(peer.frame(0x34, b"duplicate"));
        bytes.extend(peer.frame(0x21, &[0; 31]));
        bytes.extend(peer.frame(0xabcd, b"unknown"));
        bytes.extend(peer.frame(0xfe, &[]));
        peer.stream.write_all(&bytes).unwrap();
        assert_eq!(peer.read_frame(), (0x1fe, vec![]));
        for name in [
            "emptyText",
            "unicodeText",
            "micConnect",
            "micMuted",
            "home",
            "standby",
            "reject",
        ] {
            assert_eq!(peer.read_frame(), outgoing(name));
        }
        let mut bytes = peer.frame(0x24, &incoming("change"));
        bytes.extend(peer.frame(0x16, &[1, 255]));
        bytes.extend(peer.frame(1, &[0]));
        bytes.extend(peer.frame(0x22, &[]));
        peer.stream.write_all(&bytes).unwrap();
        released.recv_timeout(Duration::from_secs(2)).unwrap();
    });
    let mut engine = LanControlSessionEngine::default();
    let options = ControlSessionOptions {
        video_codec: ControlVideoCodec::HevcHdr,
        ..Default::default()
    };
    engine
        .execute(ControlSessionCommand::Configure(options.clone()))
        .unwrap();
    engine
        .execute(ControlSessionCommand::Start(request(profile, port)))
        .unwrap();
    wait_for(&mut engine, |r| {
        matches!(r, ControlSessionExecutionResult::ControlReady { .. })
    });
    assert!(engine
        .execute(ControlSessionCommand::Configure(options))
        .is_err());
    wait_for(&mut engine, |r| {
        matches!(
            r,
            ControlSessionExecutionResult::ProtocolEvent {
                event: ControlEvent::ProtocolWarning { kind: 0x21, .. },
                ..
            }
        )
    });
    let context = engine.control_context().unwrap();
    assert!(
        context.display_prohibited && context.stream_switch_acknowledged && context.keyboard.open
    );
    for command in [
        ControlCommand::SetKeyboardText(String::new()),
        ControlCommand::SetKeyboardText("你好 PS5".into()),
        ControlCommand::ConnectMicrophone,
        ControlCommand::SetMicrophoneMuted(true),
        ControlCommand::GoHome,
        ControlCommand::Standby,
        ControlCommand::CloseKeyboard { accept: false },
    ] {
        engine
            .execute(ControlSessionCommand::SendControl(command))
            .unwrap();
    }
    wait_for(&mut engine, |r| {
        matches!(
            r,
            ControlSessionExecutionResult::ProtocolEvent {
                event: ControlEvent::KeyboardClosed,
                ..
            }
        )
    });
    let context = engine.control_context().unwrap();
    assert!(!context.display_prohibited && !context.keyboard.open);
    assert!(context.microphone_connected && context.microphone_muted);
    assert_eq!(context.keyboard.submitted_counter, 2);
    assert!(engine
        .execute(ControlSessionCommand::SendControl(
            ControlCommand::SetKeyboardText("late".into())
        ))
        .is_err());
    engine.execute(ControlSessionCommand::Disconnect).unwrap();
    assert!(engine.control_context().is_none());
    release.send(()).unwrap();
    peer.join().unwrap();
}

#[test]
fn fallback_identity_handles_missing_and_invalid_ids_with_strict_mode() {
    for (invalid, strict) in [(true, false), (false, false), (true, true)] {
        let listener = listener();
        let port = listener.local_addr().unwrap().port();
        let (release, released) = mpsc::channel();
        let peer = std::thread::spawn(move || {
            let mut peer = Peer::handshake(&listener, Profile::Ps5V1, [0; 16]);
            let mut bytes = peer.response(Profile::Ps5V1);
            if invalid {
                bytes.extend(peer.frame(0x33, &[0]));
            }
            if invalid && !strict {
                bytes.extend(peer.frame(0x33, b"JABCDEFGHIJKLMNOPQRSTUVWX"));
            }
            peer.stream.write_all(&bytes).unwrap();
            released.recv_timeout(Duration::from_secs(2)).unwrap();
        });
        let mut engine = LanControlSessionEngine::with_config(config(Duration::from_millis(100)));
        engine
            .execute(ControlSessionCommand::Configure(ControlSessionOptions {
                session_id_fallback: !strict,
                ..Default::default()
            }))
            .unwrap();
        engine
            .execute(ControlSessionCommand::Start(request(Profile::Ps5V1, port)))
            .unwrap();
        let result = wait_for(&mut engine, |r| {
            matches!(
                r,
                ControlSessionExecutionResult::ControlReady { .. }
                    | ControlSessionExecutionResult::Failed { .. }
            )
        });
        if strict {
            assert!(matches!(
                result,
                ControlSessionExecutionResult::Failed { .. }
            ));
        } else {
            let context = engine.control_context().unwrap();
            let identity = context.identity.unwrap();
            assert_eq!(identity.source, SessionIdentitySource::Fallback);
            assert!((65..=78).contains(&identity.value.len()));
            engine.execute(ControlSessionCommand::Disconnect).unwrap();
        }
        release.send(()).unwrap();
        peer.join().unwrap();
    }
}

#[test]
fn submitted_pin_requires_host_success_even_with_fallback_identity() {
    let listener = listener();
    let port = listener.local_addr().unwrap().port();
    let (release, released) = mpsc::channel();
    let peer = std::thread::spawn(move || {
        let mut peer = Peer::handshake(&listener, Profile::Ps5V1, [0; 16]);
        let mut bytes = peer.response(Profile::Ps5V1);
        bytes.extend(peer.frame(0x33, &[0]));
        bytes.extend(peer.frame(4, &[]));
        peer.stream.write_all(&bytes).unwrap();
        assert_eq!(peer.read_frame(), (0x8004, b"0007".to_vec()));
        released.recv_timeout(Duration::from_secs(2)).unwrap();
    });
    let mut engine = LanControlSessionEngine::with_config(config(Duration::from_millis(100)));
    engine
        .execute(ControlSessionCommand::Start(request(Profile::Ps5V1, port)))
        .unwrap();
    wait_for(&mut engine, |r| {
        matches!(r, ControlSessionExecutionResult::AwaitingLoginPin { .. })
    });
    engine
        .execute(ControlSessionCommand::SubmitLoginPin { pin: "0007".into() })
        .unwrap();
    wait_for(&mut engine, |r| {
        matches!(r, ControlSessionExecutionResult::Failed { .. })
    });
    assert!(engine.session_info().is_none());
    release.send(()).unwrap();
    peer.join().unwrap();
}

#[test]
fn codec_configuration_supports_ps5_variants_and_ps4_h264_boundary() {
    for codec in [
        ControlVideoCodec::H264,
        ControlVideoCodec::Hevc,
        ControlVideoCodec::HevcHdr,
    ] {
        let options = ControlSessionOptions {
            video_codec: codec,
            ..Default::default()
        };
        assert!(options.validate(Profile::Ps5V1).is_ok());
        for profile in [Profile::Ps4V8, Profile::Ps4V9, Profile::Ps4V10] {
            assert_eq!(
                options.validate(profile).is_ok(),
                codec == ControlVideoCodec::H264
            );
        }
    }
}
