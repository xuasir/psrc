use psengine_takion::protocol::*;
#[test]
fn protobuf_fixed_bytes_roundtrips_packed_and_unknown() {
    let big = Message::Big(Big {
        version: 9,
        session: String::new(),
        launch_spec: String::new(),
        encrypted_key: Vec::new(),
        public_key: None,
        signature: None,
    });
    assert_eq!(
        big.encode().unwrap(),
        [8, 0, 18, 8, 8, 9, 18, 0, 26, 0, 34, 0]
    );
    let all = [
        big,
        Message::Heartbeat,
        Message::ProtocolRequest(vec![9, 12]),
        Message::ProtocolAck(Some(9)),
        Message::Senkusha(SenkushaCommand::Echo(true)),
        Message::Senkusha(SenkushaCommand::Mtu(MtuCommand {
            id: 1,
            requested: 1454,
            sent: Some(1454),
            count: Some(3),
            delay: Some(0),
            delta: Some(0),
        })),
        Message::Senkusha(SenkushaCommand::ClientMtu(ClientMtuCommand {
            id: 1,
            requested: 1454,
            enabled: true,
            downstream: Some(1454),
        })),
        Message::Senkusha(SenkushaCommand::Bandwidth(BandwidthCommand {
            id: 3,
            time: 1000,
            bandwidth: Some(15000),
            fps: Some(60),
            mtu: Some(1454),
            nalu_count: Some(7),
            total_sent: Some(100),
            upstream: Some(true),
            loss: Some(0.125),
        })),
        Message::StreamInfo(StreamInfo::input_audio()),
        Message::Microphone(MicrophoneConnection {
            id: -1,
            connected: true,
            result: Some(false),
        }),
        Message::Controller(ControllerConnection {
            id: Some(0),
            connected: Some(true),
            kind: Some(6),
        }),
        Message::Disconnect {
            reason: "Client Disconnecting".into(),
            extended: Some(EventCode {
                code: "bye".into(),
                name: None,
                description: None,
            }),
        },
    ];
    for m in all {
        assert_eq!(Message::decode(&m.encode().unwrap()).unwrap(), m);
    }
    assert_eq!(
        Message::decode(&[8, 31, 250, 1, 4, 10, 2, 9, 12]).unwrap(),
        Message::ProtocolRequest(vec![9, 12])
    );
    let unknown = Message::decode(&[8, 19, 162, 1, 3, 10, 1, b'X']).unwrap();
    assert_eq!(unknown.encode().unwrap(), [8, 19, 162, 1, 3, 10, 1, b'X']);
}
#[test]
fn protobuf_rejects_damage_missing_required_and_overflow() {
    for bad in [
        vec![],
        vec![0],
        vec![8, 128],
        vec![8, 0, 18, 0],
        vec![8, 8, 82, 3, 10, 1, 255],
        vec![8, 0, 18, 1, 255],
        vec![8, 255, 255, 255, 255, 31],
        vec![8, 31, 250, 1, 3, 10, 10, 1],
    ] {
        assert!(Message::decode(&bad).is_err(), "{bad:?}");
    }
}
