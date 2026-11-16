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
    state: ControlEngineState,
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
    pub fn new() -> Self {
        Self {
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
            state: ControlEngineState::Idle,
            mode: ControlSessionMode::FailOnStart,
            session_request_transport: Box::new(StubSessionRequestTransport),
            control_channel_transport: Box::new(StubControlChannelTransport),
            control_signal_source: Box::new(NoopControlSignalSource),
            resume_context: None,
            resume_attempts: 0,
        }
    }

    pub fn with_tcp_transport() -> Self {
        Self {
            state: ControlEngineState::Idle,
            mode: ControlSessionMode::RequireLoginPinOnStart,
            session_request_transport: Box::new(crate::TcpSessionRequestTransport),
            control_channel_transport: Box::new(StubControlChannelTransport),
            control_signal_source: Box::new(NoopControlSignalSource),
            resume_context: None,
            resume_attempts: 0,
        }
    }

    pub fn with_tcp_transports() -> Self {
        Self {
            state: ControlEngineState::Idle,
            mode: ControlSessionMode::RequireLoginPinOnStart,
            session_request_transport: Box::new(crate::TcpSessionRequestTransport),
            control_channel_transport: Box::new(crate::TcpControlChannelTransport),
            control_signal_source: Box::new(NoopControlSignalSource),
            resume_context: None,
            resume_attempts: 0,
        }
    }

    pub fn with_tcp_transports_and_signal_queue() -> (Self, QueueControlSignalSink) {
        Self::with_transports_and_signal_queue(
            ControlSessionMode::RequireLoginPinOnStart,
            Box::new(crate::TcpSessionRequestTransport),
            Box::new(crate::TcpControlChannelTransport),
        )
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
