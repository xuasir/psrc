//! 独立有界推送接收任务，规格见 docs/protocol/psn-signaling.md。
use super::{bounded, Notice, PsnClient, SignalConfig};
use crate::{RemoteError, Result};
use app_core::CancellationToken;
use futures_util::{SinkExt, StreamExt};
use std::{
    sync::{Arc, Mutex},
    time::Instant,
};
use tokio::{
    sync::{mpsc, OwnedSemaphorePermit, Semaphore},
    task::JoinHandle,
};
use tokio_tungstenite::{
    tungstenite::{client::IntoClientRequest, protocol::WebSocketConfig, Message},
    WebSocketStream,
};

pub(super) const IDLE_NOTICE_WAIT: &str = "PSN推送轮询";

struct Envelope {
    notice: Notice,
    _permit: OwnedSemaphorePermit,
}
pub(super) struct Push {
    receiver: mpsc::Receiver<Envelope>,
    health: Arc<Mutex<Option<RemoteError>>>,
    stop: CancellationToken,
    parent: Arc<Mutex<Option<CancellationToken>>>,
    task: Option<JoinHandle<()>>,
}
impl Push {
    pub async fn connect(
        client: &PsnClient,
        config: SignalConfig,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<Self> {
        config.validate()?;
        log::info!("PSN连接阶段：stage=push_address");
        let url = client.push_address(deadline, token).await?;
        let mut socket = None;
        for refresh in [false, true] {
            let credentials = client.credentials(refresh, deadline, token).await?;
            let mut request = url
                .as_str()
                .into_client_request()
                .map_err(|_| RemoteError::Invalid("推送握手"))?;
            for (name, value) in [
                ("Sec-WebSocket-Protocol", "np-pushpacket"),
                ("User-Agent", "WebSocket++/0.8.2"),
                ("X-PSN-APP-TYPE", "REMOTE_PLAY"),
                ("X-PSN-APP-VER", "RemotePlay/1.0"),
                ("X-PSN-KEEP-ALIVE-STATUS-TYPE", "3"),
                ("X-PSN-OS-VER", "Windows/10.0"),
                ("X-PSN-PROTOCOL-VERSION", "2.1"),
                ("X-PSN-RECONNECTION", "false"),
            ] {
                request.headers_mut().insert(
                    tokio_tungstenite::tungstenite::http::header::HeaderName::from_bytes(
                        name.as_bytes(),
                    )
                    .unwrap(),
                    value.parse().unwrap(),
                );
            }
            request.headers_mut().insert(
                "Authorization",
                format!("Bearer {}", credentials.bearer())
                    .parse()
                    .map_err(|_| RemoteError::Invalid("推送授权字段"))?,
            );
            let websocket = WebSocketConfig::default()
                .max_message_size(Some(65536))
                .max_frame_size(Some(65536))
                .write_buffer_size(0)
                .max_write_buffer_size(65536);
            log::info!("PSN连接阶段：stage=push_handshake refresh={refresh}");
            let result = client
                .open_push(request, websocket, deadline, token)
                .await
                .inspect_err(|error| {
                    log::warn!("PSN推送握手失败：stage=push_handshake cause={error}")
                });
            match result {
                Err(RemoteError::Service(401)) if !refresh => continue,
                Err(RemoteError::Service(401)) => return Err(RemoteError::Authorization),
                result => {
                    socket = Some(result?);
                    break;
                }
            }
        }
        let socket = socket.ok_or(RemoteError::Authorization)?;
        let (sender, receiver) = mpsc::channel(config.notices);
        let health = Arc::new(Mutex::new(None));
        let task_health = health.clone();
        let stop = CancellationToken::default();
        let task_stop = stop.clone();
        // 创建已提交后，推送继续提供有限归属清理证据，由生命周期显式关闭。
        let parent = stop.clone();
        let attached_parent = Arc::new(Mutex::new(None));
        let task_parent = attached_parent.clone();
        let task = tokio::spawn(super::with_current_log_context(async move {
            let result = receive(socket, sender, config, &parent, &task_stop, task_parent).await;
            if let Err(error) = result {
                *task_health.lock().unwrap_or_else(|e| e.into_inner()) = Some(error);
            }
        }));
        Ok(Self {
            receiver,
            health,
            stop,
            parent: attached_parent,
            task: Some(task),
        })
    }
    pub async fn next(
        &mut self,
        stage: &'static str,
        deadline: Instant,
        token: &CancellationToken,
    ) -> Result<Notice> {
        if let Some(error) = self.health.lock().unwrap_or_else(|e| e.into_inner()).take() {
            return Err(error);
        }
        let envelope = bounded(
            stage,
            async { Ok(self.receiver.recv().await) },
            deadline,
            token,
        )
        .await?;
        let envelope = envelope.ok_or_else(|| {
            self.health
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
                .unwrap_or(RemoteError::PsnTransport("WebSocket关闭"))
        })?;
        Ok(envelope.notice)
    }
    pub fn try_next(&mut self) -> Option<Notice> {
        self.receiver
            .try_recv()
            .ok()
            .map(|envelope| envelope.notice)
    }
    pub fn attach_parent(&self, token: CancellationToken) {
        *self.parent.lock().unwrap_or_else(|e| e.into_inner()) = Some(token);
    }
    pub async fn shutdown(&mut self) {
        self.stop.cancel();
        self.receiver.close();
        while self.receiver.try_recv().is_ok() {}
        if let Some(mut task) = self.task.take() {
            if tokio::time::timeout(std::time::Duration::from_millis(100), &mut task)
                .await
                .is_err()
            {
                task.abort();
                let _ = task.await;
            }
        }
    }
}
impl Drop for Push {
    fn drop(&mut self) {
        self.stop.cancel();
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}
async fn receive(
    mut socket: WebSocketStream<reqwest::Upgraded>,
    sender: mpsc::Sender<Envelope>,
    config: SignalConfig,
    parent: &CancellationToken,
    stop: &CancellationToken,
    attached_parent: Arc<Mutex<Option<CancellationToken>>>,
) -> Result<()> {
    let budget = Arc::new(Semaphore::new(config.notice_bytes));
    let mut ping = Instant::now() + config.ping_interval;
    let mut pong = None;
    loop {
        if attached_parent
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(CancellationToken::is_cancelled)
        {
            return Err(RemoteError::Cancelled);
        }
        if parent.is_cancelled() {
            return Err(RemoteError::Cancelled);
        }
        if stop.is_cancelled() {
            return Ok(());
        }
        let wake = pong.unwrap_or(ping);
        let message = tokio::select! {
            message=socket.next()=>message,
            _=tokio::time::sleep_until(wake.into())=>{
                if pong.is_some(){return Err(RemoteError::Timeout("推送PONG"));}
                bounded(
                    "推送PING",
                    async {
                        socket.send(Message::Ping(Vec::new().into()))
                            .await
                            .map_err(|_| RemoteError::PsnTransport("推送PING"))
                    },
                    Instant::now() + config.pong_timeout,
                    parent,
                ).await?;
                pong=Some(Instant::now()+config.pong_timeout);continue;
            },
            _=tokio::time::sleep(std::time::Duration::from_millis(10))=>continue,
        }
        .ok_or(RemoteError::PsnTransport("WebSocket关闭"))?
        .map_err(|_| RemoteError::PsnTransport("WebSocket接收"))?;
        match message {
            Message::Pong(bytes) if bytes.is_empty() => {
                pong = None;
                ping = Instant::now() + config.ping_interval;
            }
            Message::Ping(bytes) => {
                bounded(
                    "推送PONG",
                    async {
                        socket
                            .send(Message::Pong(bytes))
                            .await
                            .map_err(|_| RemoteError::PsnTransport("推送PONG"))
                    },
                    Instant::now() + config.pong_timeout,
                    parent,
                )
                .await?
            }
            Message::Close(_) => return Err(RemoteError::PsnTransport("WebSocket关闭")),
            message @ (Message::Text(_) | Message::Binary(_)) => {
                let bytes = message.into_data();
                let notice = match Notice::parse(&bytes) {
                    Ok(notice) => notice,
                    Err(error) => {
                        log::warn!("PSN推送通知解析忽略：{error}");
                        continue;
                    }
                };
                let permit = budget
                    .clone()
                    .try_acquire_many_owned(bytes.len().max(1) as u32)
                    .map_err(|_| RemoteError::Backpressure)?;
                sender
                    .try_send(Envelope {
                        notice,
                        _permit: permit,
                    })
                    .map_err(|_| RemoteError::Backpressure)?;
            }
            _ => {}
        }
    }
}
