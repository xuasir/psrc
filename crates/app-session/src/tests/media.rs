use super::*;
use psengine_ctrl::*;
use psengine_takion::{
    launch::VideoCodec,
    media::*,
    protocol::{Message, StreamInfo},
};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
struct MediaControl {
    context: ControlSessionContext,
    count: u8,
}
impl ControlSessionEngine for MediaControl {
    fn execute(
        &mut self,
        c: ControlSessionCommand,
    ) -> Result<ControlSessionExecutionResult, ControlProtocolError> {
        Ok(match c {
            ControlSessionCommand::Start(_) | ControlSessionCommand::Resume => {
                self.count += 1;
                if self.context.session_nonce.is_some() {
                    self.context.session_nonce = Some([self.count; 16]);
                }
                ControlSessionExecutionResult::ControlReady {
                    host_id: "console".into(),
                    at: "now".into(),
                    message: "control".into(),
                    session_id: "session".into(),
                    server_type: Some(2),
                    prohibited: false,
                    context: self.context.clone(),
                }
            }
            ControlSessionCommand::ReportTransportInterruption { reason } => {
                ControlSessionExecutionResult::Interrupted {
                    host_id: "console".into(),
                    at: "now".into(),
                    message: reason.clone(),
                    reported_rp_version: None,
                    application_reason: None,
                    interruption_reason: Some(reason),
                    resume_attempt: 0,
                    resume_attempt_limit: 3,
                }
            }
            ControlSessionCommand::Disconnect => ControlSessionExecutionResult::Disconnected {
                host_id: Some("console".into()),
                at: "now".into(),
                message: "done".into(),
            },
            _ => ControlSessionExecutionResult::Noop {
                host_id: None,
                at: "now".into(),
                message: String::new(),
            },
        })
    }
}
#[derive(Default)]
struct Captured {
    nonces: Vec<[u8; 16]>,
    stops: usize,
    codec: Option<VideoCodec>,
}
struct MediaFixture {
    captured: Arc<Mutex<Captured>>,
    events: VecDeque<MediaEngineEvent>,
}
impl MediaEngine for MediaFixture {
    fn start(&mut self, r: MediaStartRequest) -> psengine_takion::Result<()> {
        let mut c = self.captured.lock().unwrap();
        c.nonces.push(r.nonce);
        c.codec = Some(r.options.codec);
        assert_eq!(r.peer.ip().to_string(), "127.0.0.1");
        assert_eq!(&*r.session_id, "session");
        assert_eq!(r.options.width, 1280);
        self.events.clear();
        self.events.push_back(MediaEngineEvent::Ready {
            host_id: "old-host".into(),
            info: StreamInfo::input_audio(),
        });
        self.events.push_back(MediaEngineEvent::Ready {
            host_id: r.host_id,
            info: StreamInfo::input_audio(),
        });
        Ok(())
    }
    fn poll(&mut self) -> Option<MediaEngineEvent> {
        self.events.pop_front()
    }
    fn command(&mut self, _: MediaCommand) -> psengine_takion::Result<()> {
        self.events.push_back(MediaEngineEvent::Failed {
            host_id: "console".into(),
            reason: "packet error".into(),
        });
        Ok(())
    }
    fn stop(&mut self) {
        self.captured.lock().unwrap().stops += 1;
        self.events.clear();
    }
    fn drain_packets(&mut self, _: usize) -> Vec<MediaEvent> {
        Vec::new()
    }
    fn dropped_packets(&self) -> u64 {
        0
    }
}
fn context(network: bool) -> ControlSessionContext {
    let mut c = ControlProtocolState::new(
        app_core::RemotePlayProtocolProfile::Ps5V1,
        ControlSessionOptions {
            video_codec: ControlVideoCodec::HevcHdr,
            ..Default::default()
        },
        Some(2),
        false,
    )
    .context()
    .clone();
    c.identity = Some(ControlSessionIdentity {
        value: "session".into(),
        source: SessionIdentitySource::Host,
    });
    if network {
        c.session_nonce = Some([1; 16]);
        c.peer_address = Some("127.0.0.1:9295".parse().unwrap());
    }
    c
}
#[test]
fn media_readiness_recovery_and_context_generation_follow_real_events() {
    let captured = Arc::new(Mutex::new(Captured::default()));
    let mut service = SessionService::new_with_dependencies(
        StubSessionAdapter,
        Box::new(psengine_registry::StatefulRegistrationEngine::simulated()),
        Box::new(MediaControl {
            context: context(true),
            count: 0,
        }),
        Box::new(NoopRegistrationRecordSink),
    )
    .with_media_engine(Box::new(MediaFixture {
        captured: captured.clone(),
        events: VecDeque::new(),
    }));
    service
        .configure_media(psengine_takion::launch::VideoOptions {
            width: 1280,
            height: 720,
            ..Default::default()
        })
        .unwrap();
    service.connect("console".into()).unwrap();
    assert_eq!(
        service.snapshot().phase,
        app_core::SessionPhase::Authenticating
    );
    assert!(service.snapshot().control_ready);
    service.poll_media_signal().unwrap();
    assert_eq!(
        service.snapshot().phase,
        app_core::SessionPhase::Authenticating
    );
    service.poll_media_signal().unwrap();
    assert_eq!(service.snapshot().phase, app_core::SessionPhase::Streaming);
    assert!(service.media_stream_info().is_some());
    assert_eq!(captured.lock().unwrap().codec, Some(VideoCodec::HevcHdr));
    service
        .send_media_command(MediaCommand::Message {
            channel: 2,
            message: Message::IdrRequest,
        })
        .unwrap();
    service.poll_media_signal().unwrap();
    assert_eq!(service.snapshot().phase, app_core::SessionPhase::Error);
    assert!(service.snapshot().recovery.interrupted);
    assert!(service.media_stream_info().is_none());
    service.resume().unwrap();
    assert_eq!(captured.lock().unwrap().nonces, [[1; 16], [2; 16]]);
    service.disconnect();
    assert_eq!(service.snapshot().phase, app_core::SessionPhase::Idle);
    assert!(service
        .poll_media_signal()
        .unwrap()
        .snapshot
        .active_host_id
        .is_none());
}
#[test]
fn enabled_media_requires_network_context_and_default_tests_are_explicit() {
    let captured = Arc::new(Mutex::new(Captured::default()));
    let mut service = SessionService::new_with_dependencies(
        StubSessionAdapter,
        Box::new(psengine_registry::StatefulRegistrationEngine::simulated()),
        Box::new(MediaControl {
            context: context(false),
            count: 0,
        }),
        Box::new(NoopRegistrationRecordSink),
    )
    .with_media_engine(Box::new(MediaFixture {
        captured: captured.clone(),
        events: VecDeque::new(),
    }));
    service.connect("console".into()).unwrap();
    assert_eq!(service.snapshot().phase, app_core::SessionPhase::Error);
    assert!(captured.lock().unwrap().nonces.is_empty());
    assert!(!service.snapshot().control_ready);
    let mut default = SessionService::new_with_dependencies(
        StubSessionAdapter,
        Box::new(psengine_registry::StatefulRegistrationEngine::simulated()),
        Box::new(MediaControl {
            context: context(false),
            count: 0,
        }),
        Box::new(NoopRegistrationRecordSink),
    );
    default.connect("console".into()).unwrap();
    assert_eq!(
        default.snapshot().phase,
        app_core::SessionPhase::Authenticating
    );
    assert!(default.snapshot().control_ready);
}
