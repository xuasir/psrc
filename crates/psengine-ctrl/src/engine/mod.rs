mod execute;
mod flow;

use crate::{
    ControlChannelTransport, ControlSessionMode, ControlSignalSource, NoopControlSignalSource,
    QueueControlSignalSink, QueueControlSignalSource, SessionRequestTransport,
    StubControlChannelTransport, StubSessionRequestTransport,
};

#[derive(Debug, Clone, PartialEq, Eq)]
enum ControlEngineState {
    Idle,
    AwaitingLoginPin {
        host_id: String,
        pin_incorrect: bool,
    },
    Ready {
        host_id: String,
    },
    Interrupted {
        host_id: String,
        reason: String,
    },
}

pub struct StatefulControlSessionEngine {
    real: Option<crate::LanControlSessionEngine>,
    state: ControlEngineState,
    clock: app_core::ClockRef,
    mode: ControlSessionMode,
    session_request_transport: Box<dyn SessionRequestTransport>,
    control_channel_transport: Box<dyn ControlChannelTransport>,
    control_signal_source: Box<dyn ControlSignalSource>,
    resume_context: Option<StartFlowInput>,
    resume_attempts: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StartFlowInput {
    host_id: String,
    host_address: String,
    platform: app_core::HostPlatform,
    credentials: app_core::SessionCredentialMaterial,
}

impl StatefulControlSessionEngine {
    pub fn with_clock(mut self, clock: app_core::ClockRef) -> Self {
        if let Some(real) = &mut self.real {
            real.set_clock(clock.clone());
        }
        self.clock = clock;
        self
    }

    pub fn simulated() -> Self {
        Self {
            real: None,
            clock: app_core::system_clock(),
            state: ControlEngineState::Idle,
            mode: ControlSessionMode::RequireLoginPinOnStart,
            session_request_transport: Box::new(StubSessionRequestTransport),
            control_channel_transport: Box::new(StubControlChannelTransport),
            control_signal_source: Box::new(NoopControlSignalSource),
            resume_context: None,
            resume_attempts: 0,
        }
    }

    pub fn failing() -> Self {
        Self {
            real: None,
            clock: app_core::system_clock(),
            state: ControlEngineState::Idle,
            mode: ControlSessionMode::FailOnStart,
            session_request_transport: Box::new(StubSessionRequestTransport),
            control_channel_transport: Box::new(StubControlChannelTransport),
            control_signal_source: Box::new(NoopControlSignalSource),
            resume_context: None,
            resume_attempts: 0,
        }
    }

    pub fn new() -> Self {
        let mut engine = Self::simulated();
        engine.real = Some(crate::LanControlSessionEngine::default());
        engine
    }
    pub fn with_tcp_transport() -> Self {
        Self::new()
    }
    pub fn with_tcp_transports() -> Self {
        Self::new()
    }

    #[cfg(test)]
    pub(crate) fn with_tcp_transports_for_test(
        mode: ControlSessionMode,
        session_request_transport: Box<dyn SessionRequestTransport>,
        control_channel_transport: Box<dyn ControlChannelTransport>,
    ) -> Self {
        Self::with_tcp_transports_and_signal_source_for_test(
            mode,
            session_request_transport,
            control_channel_transport,
            Box::new(NoopControlSignalSource),
        )
    }

    #[cfg(test)]
    pub(crate) fn with_tcp_transports_and_signal_source_for_test(
        mode: ControlSessionMode,
        session_request_transport: Box<dyn SessionRequestTransport>,
        control_channel_transport: Box<dyn ControlChannelTransport>,
        control_signal_source: Box<dyn ControlSignalSource>,
    ) -> Self {
        Self {
            real: None,
            clock: app_core::system_clock(),
            state: ControlEngineState::Idle,
            mode,
            session_request_transport,
            control_channel_transport,
            control_signal_source,
            resume_context: None,
            resume_attempts: 0,
        }
    }

    pub fn with_transport(
        mode: ControlSessionMode,
        session_request_transport: Box<dyn SessionRequestTransport>,
    ) -> Self {
        Self::with_transports(
            mode,
            session_request_transport,
            Box::new(StubControlChannelTransport),
        )
    }

    pub fn with_transports(
        mode: ControlSessionMode,
        session_request_transport: Box<dyn SessionRequestTransport>,
        control_channel_transport: Box<dyn ControlChannelTransport>,
    ) -> Self {
        Self::with_transports_and_signal_source(
            mode,
            session_request_transport,
            control_channel_transport,
            Box::new(NoopControlSignalSource),
        )
    }

    pub fn with_transports_and_signal_source(
        mode: ControlSessionMode,
        session_request_transport: Box<dyn SessionRequestTransport>,
        control_channel_transport: Box<dyn ControlChannelTransport>,
        control_signal_source: Box<dyn ControlSignalSource>,
    ) -> Self {
        Self {
            real: None,
            clock: app_core::system_clock(),
            state: ControlEngineState::Idle,
            mode,
            session_request_transport,
            control_channel_transport,
            control_signal_source,
            resume_context: None,
            resume_attempts: 0,
        }
    }

    pub fn with_transports_and_signal_queue(
        mode: ControlSessionMode,
        session_request_transport: Box<dyn SessionRequestTransport>,
        control_channel_transport: Box<dyn ControlChannelTransport>,
    ) -> (Self, QueueControlSignalSink) {
        let (source, sink) = QueueControlSignalSource::new();
        (
            Self::with_transports_and_signal_source(
                mode,
                session_request_transport,
                control_channel_transport,
                Box::new(source),
            ),
            sink,
        )
    }
}

impl Default for StatefulControlSessionEngine {
    fn default() -> Self {
        Self::new()
    }
}
