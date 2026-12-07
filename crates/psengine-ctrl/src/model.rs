use crate::SESSION_NONCE_LEN;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlSessionStartRequest {
    pub launch_request: app_core::SessionLaunchRequest,
    pub host_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlSignal {
    LoginPinRequested { pin_incorrect: bool },
    Authenticated,
    TransportInterrupted { reason: String },
    TransportRestored,
    Disconnected { reason: Option<String> },
}

#[derive(Clone, PartialEq, Eq)]
pub enum ControlSessionCommand {
    Configure(crate::ControlSessionOptions),
    SendControl(crate::ControlCommand),
    Start(ControlSessionStartRequest),
    SubmitLoginPin { pin: String },
    ReportTransportInterruption { reason: String },
    Resume,
    ApplySignal { signal: ControlSignal },
    PollControlSignal,
    Disconnect,
    CancelPending,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlSessionExecutionResult {
    Connecting {
        host_id: String,
        at: String,
        message: String,
    },
    Authenticating {
        host_id: String,
        at: String,
        message: String,
    },
    AwaitingLoginPin {
        host_id: String,
        at: String,
        message: String,
        pin_incorrect: bool,
        reported_rp_version: Option<String>,
        application_reason: Option<String>,
    },
    Ready {
        host_id: String,
        at: String,
        message: String,
    },
    ControlReady {
        host_id: String,
        at: String,
        message: String,
        session_id: String,
        server_type: Option<u8>,
        prohibited: bool,
        context: crate::ControlSessionContext,
    },
    ProtocolEvent {
        host_id: String,
        at: String,
        event: crate::ControlEvent,
        context: crate::ControlSessionContext,
    },
    Interrupted {
        host_id: String,
        at: String,
        message: String,
        reported_rp_version: Option<String>,
        application_reason: Option<String>,
        interruption_reason: Option<String>,
        resume_attempt: u32,
        resume_attempt_limit: u32,
    },
    Noop {
        host_id: Option<String>,
        at: String,
        message: String,
    },
    Cancelled {
        host_id: Option<String>,
        at: String,
        message: String,
    },
    Disconnected {
        host_id: Option<String>,
        at: String,
        message: String,
    },
    Failed {
        host_id: Option<String>,
        at: String,
        message: String,
        reported_rp_version: Option<String>,
        application_reason: Option<String>,
    },
}

#[derive(Clone, PartialEq, Eq)]
pub struct SessionRequestBuildInput {
    pub host: String,
    pub port: u16,
    pub platform: app_core::HostPlatform,
    pub rp_regist_key: String,
    pub rp_version: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct SessionRequestBuildOutput {
    pub request_path: String,
    pub request_header_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionResponseEnvelope {
    pub status_code: u16,
    pub rp_nonce: Option<String>,
    pub rp_version: Option<String>,
    pub rp_application_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionRequestResult {
    Success {
        nonce: [u8; SESSION_NONCE_LEN],
        reported_rp_version: Option<String>,
    },
    NonceInvalid {
        reported_rp_version: Option<String>,
        application_reason: Option<String>,
        message: String,
    },
    VersionMismatch {
        reported_rp_version: String,
        application_reason: Option<String>,
    },
    ApplicationRejected {
        application_reason: String,
        reported_rp_version: Option<String>,
    },
    HeaderInvalid {
        message: String,
    },
}

macro_rules! redacted_debug {
    ($($name:ident),*) => { $(impl std::fmt::Debug for $name {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(concat!(stringify!($name), "([REDACTED])")) }
    })* };
}
redacted_debug!(
    ControlSessionCommand,
    SessionRequestBuildInput,
    SessionRequestBuildOutput
);
