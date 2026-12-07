use super::*;
#[test]
fn decoder_rejection_discards_video_on_acceptance_and_backpressure_preserves_queue() {
    let config = MediaNetworkConfig::default();
    let (commands, pending) = mpsc::sync_channel(1);
    let (_events, receiver) = mpsc::channel();
    let mut queue = PacketQueue {
        packets: VecDeque::new(),
        bytes: 0,
        drops: 0,
    };
    let now = Instant::now();
    queue
        .push(
            MediaEvent::Encoded(StreamEvent::Video(EncodedVideo {
                frame: 1,
                profile: 0,
                codec: psengine_stream::Codec::H264,
                wire_codec: 1,
                data: vec![1, 2, 3],
                first_receive: now,
                last_receive: now,
                recovered: 0,
                network_missing: 0,
                independent: true,
                reference: None,
                references: vec![],
                repaired: false,
            })),
            &config,
        )
        .unwrap();
    queue
        .push(
            MediaEvent::Encoded(StreamEvent::VideoConfig(psengine_stream::VideoConfig {
                profile: 0,
                codec: psengine_stream::Codec::H264,
                width: 1,
                height: 1,
                header: vec![4],
            })),
            &config,
        )
        .unwrap();
    queue
        .push(
            MediaEvent::Encoded(StreamEvent::Audio(psengine_stream::EncodedAudio {
                frame: 1,
                kind: psengine_stream::AudioKind::Audio,
                codec: 5,
                data: vec![5],
                received: now,
                recovered: false,
            })),
            &config,
        )
        .unwrap();
    let packets = Arc::new(Mutex::new(queue));
    let mut engine = LanMediaEngine::with_config(config);
    engine.active = Some(Active {
        task: BackgroundTask::spawn(|_| {}),
        commands,
        events: receiver,
        packets: packets.clone(),
        remote: false,
        probed: true,
        activated: true,
        ready: true,
    });
    engine
        .command(MediaCommand::Message {
            channel: 2,
            message: Message::IdrRequest,
        })
        .unwrap();
    assert!(matches!(
        engine.command(MediaCommand::DecoderRejected { frame: 1 }),
        Err(TakionError::Backpressure)
    ));
    {
        let queue = packets.lock().unwrap();
        assert_eq!((queue.packets.len(), queue.bytes, queue.drops), (3, 5, 0));
    }
    pending.recv().unwrap();
    engine
        .command(MediaCommand::DecoderRejected { frame: 1 })
        .unwrap();
    // worker 尚未消费命令，播放器立刻取包仍只取得音频和配置。
    let events = engine.drain_packets(128);
    assert_eq!(events.len(), 2);
    assert!(matches!(
        events[0],
        MediaEvent::Encoded(StreamEvent::VideoConfig(_))
    ));
    assert!(matches!(
        events[1],
        MediaEvent::Encoded(StreamEvent::Audio(_))
    ));
    assert_eq!(packets.lock().unwrap().drops, 1);
    assert_eq!(packets.lock().unwrap().bytes, 0);
    assert!(matches!(
        pending.recv().unwrap(),
        WorkerCommand::Media(MediaCommand::DecoderRejected { frame: 1 })
    ));
}
#[test]
fn stream_info_output_budget_includes_audio_extensions_and_protobuf_overhead() {
    let mut info = StreamInfo::input_audio();
    info.resolutions = vec![crate::protocol::Resolution {
        width: 1920,
        height: 1080,
        video_header: vec![1; 9],
    }];
    info.audio_channels = vec![
        crate::protocol::AudioChannel {
            kind: u32::MAX,
            header: info.audio_header.clone(),
            raw_pcm: Some(true),
        };
        16
    ];
    let encoded_size = Message::StreamInfo(info.clone()).encode().unwrap().len();
    let event = MediaEvent::StreamInfo(info);
    assert_eq!(packet_size(&event), encoded_size);
    let config = MediaNetworkConfig {
        packet_byte_limit: crate::MAX_MESSAGE,
        ..Default::default()
    };
    let mut queue = PacketQueue {
        packets: VecDeque::new(),
        bytes: 0,
        drops: 0,
    };
    let fill = crate::MAX_MESSAGE - encoded_size + 1;
    queue
        .push(
            MediaEvent::Control(ControlData {
                channel: 1,
                kind: 7,
                first_sequence: 1,
                last_sequence: 1,
                payload: vec![0; fill],
            }),
            &config,
        )
        .unwrap();
    assert!(matches!(
        queue.push(event, &config),
        Err(TakionError::Backpressure)
    ));
    assert_eq!(
        (queue.bytes, queue.packets.len(), queue.drops),
        (fill, 1, 0)
    );
}
#[test]
fn encoded_output_pressure_invalidates_entire_pending_reference_chain() {
    let now = Instant::now();
    let config = MediaNetworkConfig {
        packet_limit: 2,
        ..Default::default()
    };
    let mut queue = PacketQueue {
        packets: VecDeque::new(),
        bytes: 0,
        drops: 0,
    };
    let video = |frame| {
        MediaEvent::Encoded(StreamEvent::Video(EncodedVideo {
            frame,
            profile: 0,
            codec: psengine_stream::Codec::H264,
            wire_codec: 1,
            data: vec![1, 2, 3],
            first_receive: now,
            last_receive: now,
            recovered: 0,
            network_missing: 0,
            independent: frame == 1,
            reference: Some(frame - 1),
            references: vec![frame - 1],
            repaired: false,
        }))
    };
    queue.push(video(1), &config).unwrap();
    queue.push(video(2), &config).unwrap();
    assert_eq!(
        queue
            .push(
                MediaEvent::Feedback(FeedbackPacket {
                    state: false,
                    sequence: 0,
                    position: 0,
                    payload: vec![1]
                }),
                &config
            )
            .unwrap(),
        Some(1)
    );
    assert_eq!(queue.drops, 2);
    assert_eq!(queue.bytes, 1);
    assert_eq!(queue.packets.len(), 1);
    queue.discard_video();
    assert_eq!(queue.packets.len(), 1);
}
#[test]
fn output_pressure_preserves_reliable_control_and_counts_av_loss() {
    let config = MediaNetworkConfig {
        packet_limit: 1,
        ..Default::default()
    };
    let mut queue = PacketQueue {
        packets: VecDeque::new(),
        bytes: 0,
        drops: 0,
    };
    let control = MediaEvent::Control(ControlData {
        channel: 1,
        kind: 7,
        first_sequence: 1,
        last_sequence: 1,
        payload: vec![1],
    });
    let mut raw = vec![0; 21];
    raw[0] = 3;
    let av = MediaEvent::Av(AvPacket {
        received_at: Instant::now(),
        header: AvHeader::parse(crate::TakionVersion::Ps5, &raw).unwrap(),
        position: 0,
        payload: vec![2],
    });
    queue.push(av.clone(), &config).unwrap();
    queue.push(control.clone(), &config).unwrap();
    queue.push(av, &config).unwrap();
    assert_eq!(queue.drops, 2);
    assert_eq!(queue.packets.front(), Some(&control));
    assert!(matches!(
        queue.push(control.clone(), &config),
        Err(TakionError::Backpressure)
    ));
    assert_eq!(queue.packets.front(), Some(&control));
}
