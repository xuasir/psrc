#![allow(dead_code)]
use app_core::CancellationToken;
use futures_util::{SinkExt, StreamExt};
use psengine_remote::signaling::*;
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    task::{JoinHandle, JoinSet},
};
use tokio_tungstenite::tungstenite::{
    handshake::server::{Request, Response},
    Message,
};
pub const ID: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
pub const ACCOUNT: u64 = 123456789;
pub fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(2)
}
pub fn config() -> SignalConfig {
    SignalConfig {
        stage_timeout: Duration::from_secs(1),
        ping_interval: Duration::from_millis(20),
        pong_timeout: Duration::from_millis(30),
        ..SignalConfig::default()
    }
}
pub fn body(action: &str, request: u16) -> Value {
    let fixture: Value = serde_json::from_str(include_str!("../vectors/signaling.json")).unwrap();
    let mut body: Value =
        serde_json::from_str(fixture["cases"][0]["body"].as_str().unwrap()).unwrap();
    body["action"] = json!(action);
    body["reqId"] = json!(request);
    body["connRequest"]["sid"] = json!(22);
    body["connRequest"]["peerSid"] = json!(11);
    body["connRequest"]["localPeerAddr"]["platform"] = json!("PROSPERO");
    body
}
pub fn local_description() -> ConnectionDescription {
    let mut local =
        SessionMessage::parse(&format!("ver=1.0, type=text, body={}", body("OFFER", 1)))
            .unwrap()
            .connection
            .unwrap();
    local.sid = 11;
    local.peer_sid = 0;
    local
}
pub fn notice(kind: &str, data: Value) -> Value {
    json!({"dataType":kind,"sessionId":ID,"to":{"accountId":ACCOUNT.to_string(),"onlineId":"player"},"body":{"data":data}})
}
pub fn message(body: Value) -> Value {
    notice(
        "psn:sessionManager:sys:rps:sessionMessage:created",
        json!({"sessionMessage":{"payload":format!("ver=1.0, type=text, body={body}")}}),
    )
}
#[derive(Default)]
pub struct Credentials {
    pub refreshes: AtomicUsize,
}
impl PsnCredentialProvider for Credentials {
    fn credentials<'a>(
        &'a self,
        refresh: bool,
        _: Instant,
        _: &'a CancellationToken,
    ) -> CredentialsFuture<'a> {
        Box::pin(async move {
            if refresh {
                self.refreshes.fetch_add(1, Ordering::SeqCst);
            }
            PsnCredentials::new(
                ACCOUNT,
                if self.refreshes.load(Ordering::SeqCst) > 0 {
                    "new"
                } else {
                    "old"
                }
                .into(),
            )
        })
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    ClientDuid48,
    Silent,
    SilentStart,
    ManualNegotiation,
    PlainConfirmation,
    Conflict,
    Flood,
    NoPong,
    LostCreate,
    DelayedCreate,
    HeldCreate,
    UncertainCreate,
    SilentLostCreate,
    RejectedCreate,
    RefusedCreateConnection,
    RejectedPush,
    RejectedStart,
    UnavailableStart,
    Ps4Full,
}
#[derive(Debug, Clone)]
pub struct Captured {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Value,
}
struct State {
    start_snapshot: Mutex<Option<Value>>,
    mode: Mode,
    refresh: bool,
    posts: AtomicUsize,
    pub deleted: AtomicUsize,
    pub requests: Mutex<Vec<Captured>>,
    notices: mpsc::UnboundedSender<Value>,
    ws: String,
    base: String,
    udp: Mutex<Vec<ConnectionDescription>>,
    udp_port: AtomicUsize,
    local_sid: AtomicUsize,
    result_delay_ms: AtomicUsize,
    create_delay_ms: AtomicUsize,
    creation_context: Mutex<Option<String>>,
    verify_creation: AtomicUsize,
    delete_failures: AtomicUsize,
}
pub struct Mock {
    state: Arc<State>,
    http: JoinHandle<()>,
    ws: JoinHandle<()>,
    pub provider: Arc<Credentials>,
    pub client: Arc<PsnClient>,
}
impl Mock {
    pub fn set_start_snapshot(&self, snapshot: Value) {
        *self.state.start_snapshot.lock().unwrap() = Some(snapshot);
    }
    pub fn base_url(&self) -> &str {
        &self.state.base
    }
    pub fn set_udp(&self, descriptions: Vec<ConnectionDescription>) {
        *self.state.udp.lock().unwrap() = descriptions;
    }
    pub fn delay_create(&self, millis: usize) {
        self.state.create_delay_ms.store(millis, Ordering::SeqCst);
    }
    pub async fn new(mode: Mode, refresh: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ws_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        let ws = ws_listener.local_addr().unwrap().to_string();
        let (notices, mut receiver) = mpsc::unbounded_channel();
        let state = Arc::new(State {
            start_snapshot: Mutex::new(None),
            mode,
            refresh,
            posts: AtomicUsize::new(0),
            deleted: AtomicUsize::new(0),
            requests: Mutex::new(Vec::new()),
            notices,
            ws,
            base: base.clone(),
            udp: Mutex::new(Vec::new()),
            udp_port: AtomicUsize::new(0),
            local_sid: AtomicUsize::new(11),
            result_delay_ms: AtomicUsize::new(0),
            create_delay_ms: AtomicUsize::new(100),
            creation_context: Mutex::new(None),
            verify_creation: AtomicUsize::new(usize::from(mode != Mode::UncertainCreate)),
            delete_failures: AtomicUsize::new(0),
        });
        let ws = tokio::spawn(async move {
            while let Ok((stream, _)) = ws_listener.accept().await {
                let socket = tokio_tungstenite::accept_hdr_async(
                    stream,
                    |request: &Request, mut response: Response| {
                        assert_eq!(request.uri().path(), "/np/pushNotification");
                        assert_eq!(request.headers()["Sec-WebSocket-Protocol"], "np-pushpacket");
                        assert_eq!(request.headers()["Authorization"], "Bearer old");
                        for (key, value) in [
                            ("User-Agent", "WebSocket++/0.8.2"),
                            ("X-PSN-APP-TYPE", "REMOTE_PLAY"),
                            ("X-PSN-APP-VER", "RemotePlay/1.0"),
                            ("X-PSN-KEEP-ALIVE-STATUS-TYPE", "3"),
                            ("X-PSN-OS-VER", "Windows/10.0"),
                            ("X-PSN-PROTOCOL-VERSION", "2.1"),
                            ("X-PSN-RECONNECTION", "false"),
                        ] {
                            assert_eq!(request.headers()[key], value);
                        }
                        if mode == Mode::RejectedPush {
                            return Err(tokio_tungstenite::tungstenite::http::Response::builder()
                                .status(403)
                                .header("Content-Type", "application/json")
                                .body(Some(r#"{"error":{"code":"push_forbidden","message":"secret"},"accessToken":"secret"}"#.into()))
                                .unwrap());
                        }
                        response
                            .headers_mut()
                            .insert("Sec-WebSocket-Protocol", "np-pushpacket".parse().unwrap());
                        Ok(response)
                    },
                )
                .await;
                let mut socket = match socket {
                    Ok(socket) => socket,
                    Err(_) if mode == Mode::RejectedPush => continue,
                    Err(error) => panic!("unexpected push handshake failure: {error}"),
                };
                loop {
                    tokio::select! {
                        outgoing=receiver.recv()=>{let Some(value)=outgoing else{break;};if socket.send(Message::Text(value.to_string().into())).await.is_err(){break;}},
                        incoming=socket.next()=>{match incoming {
                            Some(Ok(Message::Ping(bytes)))=>{if mode==Mode::NoPong{tokio::time::sleep(Duration::from_secs(10)).await;}else if socket.send(Message::Pong(bytes)).await.is_err(){break;}},
                            Some(Ok(Message::Close(_)))|None|Some(Err(_))=>break,_=>{},
                        }}
                    }
                }
            }
        });
        let task_state = state.clone();
        let http = tokio::spawn(async move {
            if mode == Mode::RefusedCreateConnection {
                let (discovery, _) = listener.accept().await.unwrap();
                drop(listener);
                handle(discovery, task_state).await;
                return;
            }
            let mut tasks = JoinSet::new();
            loop {
                tokio::select! {
                    connection=listener.accept()=>{let(stream,_)=connection.unwrap();let state=task_state.clone();tasks.spawn(async move {handle(stream,state).await;});},
                    result=tasks.join_next(),if !tasks.is_empty()=>{result.unwrap().unwrap();}
                }
            }
        });
        let provider = Arc::new(Credentials::default());
        let client = Arc::new(
            PsnClient::new(ACCOUNT, provider.clone(), Endpoints::local(&base).unwrap()).unwrap(),
        );
        Self {
            state,
            http,
            ws,
            provider,
            client,
        }
    }
    pub fn verify_creation(&self, verified: bool) {
        self.state
            .verify_creation
            .store(usize::from(verified), Ordering::SeqCst);
    }
    pub fn fail_deletes(&self, count: usize) {
        self.state.delete_failures.store(count, Ordering::SeqCst);
    }
    pub fn delay_result(&self, duration: Duration) {
        self.state
            .result_delay_ms
            .store(duration.as_millis() as usize, Ordering::SeqCst);
    }
    pub fn emit(&self, value: Value) {
        let _ = self.state.notices.send(value);
    }
    pub fn deleted(&self) -> usize {
        self.state.deleted.load(Ordering::SeqCst)
    }
    pub fn captured(&self) -> Vec<Captured> {
        self.state.requests.lock().unwrap().clone()
    }
    pub async fn stop(self) {
        self.http.abort();
        self.ws.abort();
        let _ = self.http.await;
        let _ = self.ws.await;
    }
}
async fn parse(stream: &mut TcpStream) -> Captured {
    let mut bytes = Vec::new();
    let mut chunk = [0; 4096];
    let end = loop {
        let n = stream.read(&mut chunk).await.unwrap();
        assert!(n > 0);
        bytes.extend_from_slice(&chunk[..n]);
        if let Some(i) = bytes.windows(4).position(|v| v == b"\r\n\r\n") {
            break i + 4;
        }
        assert!(bytes.len() < 65536);
    };
    let header = std::str::from_utf8(&bytes[..end]).unwrap();
    let mut lines = header.split("\r\n");
    let first = lines.next().unwrap().split_whitespace().collect::<Vec<_>>();
    let method = first[0].to_owned();
    let path = first[1].to_owned();
    let headers = lines
        .filter_map(|l| {
            l.split_once(':')
                .map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_owned()))
        })
        .collect::<Vec<_>>();
    let length = headers
        .iter()
        .find(|(k, _)| k == "content-length")
        .map(|(_, v)| v.parse::<usize>().unwrap())
        .unwrap_or(0);
    assert!(length <= 65536);
    while bytes.len() < end + length {
        let n = stream.read(&mut chunk).await.unwrap();
        assert!(n > 0);
        bytes.extend_from_slice(&chunk[..n]);
    }
    let body = if length > 0 {
        serde_json::from_slice(&bytes[end..end + length]).unwrap()
    } else {
        Value::Null
    };
    Captured {
        method,
        path,
        headers,
        body,
    }
}
async fn respond(stream: &mut TcpStream, status: u16, value: Value) {
    let body = if value.is_null() {
        String::new()
    } else {
        value.to_string()
    };
    let response=format!("HTTP/1.1 {status} Response\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len());
    let _ = stream.write_all(response.as_bytes()).await;
}
async fn confirm(stream: &mut TcpStream, mode: Mode) {
    if mode == Mode::PlainConfirmation {
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 8\r\nConnection: close\r\n\r\nAccepted").await.unwrap();
    } else {
        respond(stream, 200, Value::Null).await;
    }
}
async fn handle(mut stream: TcpStream, state: Arc<State>) {
    let request = parse(&mut stream).await;
    state.requests.lock().unwrap().push(request.clone());
    if request.path.starts_with("/np/serveraddr") {
        respond(&mut stream, 200, json!({"fqdn":state.ws})).await;
        return;
    }
    if request.method == "DELETE" {
        assert!(request.path.ends_with("/members/me"));
        state.deleted.fetch_add(1, Ordering::SeqCst);
        let failures = loop {
            let count = state.delete_failures.load(Ordering::SeqCst);
            if count == 0 {
                break false;
            }
            if state
                .delete_failures
                .compare_exchange(count, count - 1, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                break true;
            }
        };
        if !failures && state.mode == Mode::PlainConfirmation {
            confirm(&mut stream, state.mode).await;
        } else {
            respond(&mut stream, if failures { 503 } else { 404 }, Value::Null).await;
        }
        return;
    }
    if request.method == "GET"
        && request
            .path
            .starts_with("/api/sessionManager/v1/remotePlaySessions")
    {
        if !request.path.contains('?') {
            let snapshot = state.start_snapshot.lock().unwrap().clone();
            if let Some(snapshot) = snapshot {
                respond(&mut stream, 200, snapshot).await;
                return;
            }
        }
        let id = request
            .headers
            .iter()
            .find(|(key, _)| key == "x-psn-session-manager-session-ids")
            .unwrap()
            .1
            .clone();
        let context = if state.verify_creation.load(Ordering::SeqCst) == 1 && id == ID {
            state.creation_context.lock().unwrap().clone().unwrap()
        } else {
            "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".into()
        };
        respond(&mut stream, 200, json!({"remotePlaySessions":[{"sessionId":id,"members":[{"accountId":ACCOUNT.to_string(),"pushContexts":[{"pushContextId":context}]}]}]})).await;
        return;
    }
    if request.method == "POST" && request.path == "/api/sessionManager/v1/remotePlaySessions" {
        state.udp_port.store(0, Ordering::SeqCst);
        let count = state.posts.fetch_add(1, Ordering::SeqCst);
        if state.refresh && count == 0 {
            respond(&mut stream, 401, Value::Null).await;
            return;
        }
        assert_eq!(
            request.body["remotePlaySessions"][0]["members"][0]["accountId"],
            "me"
        );
        assert_eq!(
            request.body["remotePlaySessions"][0]["members"][0]["pushContexts"][0]["pushContextId"]
                .as_str()
                .unwrap()
                .len(),
            36
        );
        *state.creation_context.lock().unwrap() = Some(
            request.body["remotePlaySessions"][0]["members"][0]["pushContexts"][0]["pushContextId"]
                .as_str()
                .unwrap()
                .into(),
        );
        if state.mode == Mode::RejectedCreate {
            respond(
                &mut stream,
                403,
                json!({"error":{"code":2182118,"message":"secret"},"accessToken":"secret"}),
            )
            .await;
            return;
        }
        if state.mode == Mode::Flood {
            for _ in 0..8 {
                let _ = state.notices.send(notice("test:flood", json!({})));
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        } else if !matches!(state.mode, Mode::Silent | Mode::SilentLostCreate) {
            let client_duid = if state.mode == Mode::ClientDuid48 {
                "0000000700410080341d63c6deb8cc3428013f4311a9440e"
            } else {
                "me"
            };
            let _=state.notices.send(notice("psn:sessionManager:sys:rps:members:created",json!({"members":[{"deviceUniqueId":client_duid,"platform":"REMOTE_PLAY","accountId":ACCOUNT.to_string()}]})));
            let _ = state.notices.send(notice(
                "psn:sessionManager:sys:remotePlaySession:created",
                json!({}),
            ));
        }
        if matches!(
            state.mode,
            Mode::LostCreate | Mode::SilentLostCreate | Mode::UncertainCreate
        ) {
            return;
        }
        if state.mode == Mode::DelayedCreate {
            tokio::time::sleep(Duration::from_millis(
                state.create_delay_ms.load(Ordering::SeqCst) as u64,
            ))
            .await;
        }
        if state.mode == Mode::HeldCreate {
            std::future::pending::<()>().await;
        }
        respond(&mut stream,201,json!({"remotePlaySessions":[{"sessionId":ID,"members":[{"accountId":ACCOUNT.to_string()}]}]})).await;
        return;
    }
    if request.path == "/asm/v1/apps/me/baseUrls/userProfile" {
        respond(&mut stream, 200, json!({"url":state.base})).await;
        return;
    }
    if request.path == "/api/cloudAssistedNavigation/v2/users/me/commands"
        || request.path.contains("/remoteConsole/wakeUp")
    {
        if state.mode == Mode::UnavailableStart {
            respond(&mut stream, 503, Value::Null).await;
            return;
        }
        if state.mode == Mode::RejectedStart {
            respond(
                &mut stream,
                403,
                json!({"error":{"code":"start_forbidden","message":"secret"}}),
            )
            .await;
            return;
        }
        if matches!(state.mode, Mode::Silent | Mode::SilentStart) {
            respond(&mut stream, 200, serde_json::json!({})).await;
            return;
        }
        let fixture: Value =
            serde_json::from_str(include_str!("../vectors/signaling.json")).unwrap();
        let _ = state.notices.send(notice(
            "psn:sessionManager:sys:rps:customData1:updated",
            json!({"customData1":fixture["customData1"]}),
        ));
        if state.mode != Mode::Ps4Full {
            let _=state.notices.send(notice("psn:sessionManager:sys:rps:members:created",json!({"members":[{"deviceUniqueId":"22".repeat(32),"platform":"PS5","accountId":ACCOUNT.to_string()}]})));
        }
        let _=state.notices.send(notice("psn:sessionManager:sys:rps:members:created",json!({"members":[{"deviceUniqueId":"11".repeat(32),"platform":"PS5","accountId":ACCOUNT.to_string()}]})));
        if state.mode != Mode::ManualNegotiation {
            let _ = state.notices.send(message(host_body(&state, "OFFER", 100)));
        }
        confirm(&mut stream, state.mode).await;
        return;
    }
    if request.path.ends_with("/sessionMessage") {
        assert_eq!(request.body["channel"], "remote_play:1");
        assert_eq!(request.body["to"][0]["deviceUniqueId"], "11".repeat(32));
        let payload = request.body["payload"].as_str().unwrap();
        let data: Value =
            serde_json::from_str(payload.strip_prefix("ver=1.0, type=text, body=").unwrap())
                .unwrap();
        let req = data["reqId"].as_u64().unwrap() as u16;
        if state.mode == Mode::ManualNegotiation {
            confirm(&mut stream, state.mode).await;
            return;
        }
        let control = state.udp_port.load(Ordering::SeqCst) == 0;
        if data["action"] == "RESULT" {
            tokio::time::sleep(Duration::from_millis(
                state.result_delay_ms.load(Ordering::SeqCst) as u64,
            ))
            .await;
        }
        match data["action"].as_str().unwrap() {
            "OFFER" => {
                state.local_sid.store(
                    data["connRequest"]["sid"].as_u64().unwrap() as usize,
                    Ordering::SeqCst,
                );
                let mut duplicate = host_body(&state, "OFFER", if control { 100 } else { 102 });
                if state.mode == Mode::Conflict {
                    duplicate["connRequest"]["candidate"][0]["port"] = json!(51000);
                }
                let _ = state.notices.send(message(duplicate));
                if state.mode != Mode::Conflict {
                    let _ = state.notices.send(message(
                        json!({"action":"RESULT","reqId":req,"error":0,"connRequest":{}}),
                    ));
                }
            }
            "ACCEPT" => {
                let _ = state.notices.send(message(host_body(
                    &state,
                    "ACCEPT",
                    if control { 101 } else { 103 },
                )));
                if control {
                    state.udp_port.store(1, Ordering::SeqCst);
                    if !state.udp.lock().unwrap().is_empty() {
                        // 数据OFFER可在控制ACCEPT返回前到达。
                        let _ = state.notices.send(message(host_body(&state, "OFFER", 102)));
                    }
                }
            }
            _ => {}
        }
        confirm(&mut stream, state.mode).await;
        return;
    }
    panic!("unexpected request: {request:?}");
}

fn host_body(state: &State, action: &str, request: u16) -> Value {
    let description = state
        .udp
        .lock()
        .unwrap()
        .get(state.udp_port.load(Ordering::SeqCst))
        .cloned();
    if let Some(mut connection) = description {
        if action == "ACCEPT" {
            connection.peer_sid = state.local_sid.load(Ordering::SeqCst) as u16;
        }
        let payload = SessionMessage {
            action: if action == "OFFER" {
                Action::Offer
            } else {
                Action::Accept
            },
            request_id: request,
            error: 0,
            connection: Some(connection),
        }
        .payload()
        .unwrap();
        serde_json::from_str(payload.strip_prefix("ver=1.0, type=text, body=").unwrap()).unwrap()
    } else {
        body(action, request)
    }
}
