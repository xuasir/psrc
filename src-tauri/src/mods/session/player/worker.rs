use super::*;
use crate::mods::session::SessionProvider;
use psengine_ctrl::{ControlCommand, ControlEvent};
use psrc_media::{
    audio::MicrophoneEncoder,
    stream::{MediaMode, MediaPacketizer},
    voice::MicrophoneProcessor,
};
use std::{
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};
mod audio_route;
mod media;
mod microphone;
use audio_route::{AutomaticAudio, MicrophoneRoute};

pub(super) struct PlayerState {
    pub snapshot: PlaybackSnapshot,
    receiver: Receiver<QueuedAction>,
    packets: MediaPacketizer,
    started: bool,
    pub(super) preparing: Option<super::direct::Pending>,
    paused: bool,
    microphone_setup: bool,
    microphone_echo: Option<bool>,
    microphone_intent: bool,
    bluetooth_microphone: Option<(String, app_input::dualsense::MicrophoneSource, u32)>,
    automatic_audio: AutomaticAudio,
    microphone_generation: u64,
    microphone_deadline: Option<Instant>,
    encoder: Option<MicrophoneEncoder>,
    voice: MicrophoneProcessor,
    retry_at: Option<Instant>,
    first_deadline: Option<Instant>,
    stall_recoveries: u8,
    last_progress: Instant,
    audio_baseline: u64,
    next_publication: Instant,
    bitrate_start: Instant,
    bitrate_bytes: u64,
    surface_active: bool,
    saved_pin_attempted: bool,
    background_paused: bool,
    awake: super::power::AwakeGuard,
}
impl PlayerState {
    pub(super) fn reset_voice(&mut self) {
        self.voice.reset();
    }
    pub fn new(snapshot: PlaybackSnapshot, receiver: Receiver<QueuedAction>) -> Self {
        let packets = MediaPacketizer::new(
            snapshot.config.codec(),
            snapshot.config.fps,
            snapshot.config.mode,
        );
        Self {
            snapshot,
            receiver,
            packets,
            started: false,
            preparing: None,
            paused: false,
            microphone_setup: false,
            microphone_echo: None,
            microphone_intent: true,
            bluetooth_microphone: None,
            automatic_audio: AutomaticAudio::default(),
            microphone_generation: 0,
            microphone_deadline: None,
            encoder: None,
            voice: MicrophoneProcessor::default(),
            retry_at: None,
            first_deadline: None,
            stall_recoveries: 0,
            last_progress: Instant::now(),
            audio_baseline: 0,
            next_publication: Instant::now(),
            bitrate_start: Instant::now(),
            bitrate_bytes: 0,
            surface_active: true,
            saved_pin_attempted: false,
            background_paused: false,
            awake: Default::default(),
        }
    }
    fn generation(&mut self, service: &super::super::SessionService, player: &Player) {
        service
            .app_handle
            .state::<crate::AppState>()
            .controllers
            .host
            .microphone(self.snapshot.generation, true);
        service
            .app_handle
            .state::<crate::AppState>()
            .controllers
            .host
            .media(self.snapshot.generation, false);
        player.native.pause(true);
        player.native.microphone(true);
        let _ = self.awake.update(false);
        player.native.events();
        player.native.microphone_pcm();
        self.snapshot.generation = service.player.next_generation();
        service
            .app_handle
            .state::<crate::AppState>()
            .controllers
            .host
            .route(self.snapshot.generation, false);
        self.snapshot.first_media = false;
        self.snapshot.login_pin_incorrect = None;
        self.saved_pin_attempted = false;
        self.snapshot.keyboard_text = None;
        self.packets.reset();
        self.encoder = None;
        self.voice.reset();
        self.microphone_setup = false;
        self.microphone_echo = None;
        self.snapshot.microphone_pending = false;
        self.microphone_generation = 0;
        self.automatic_audio = AutomaticAudio::default();
        self.bluetooth_microphone = None;
        self.snapshot.microphone_muted = true;
        self.microphone_deadline = None;
        self.first_deadline = None;
        self.last_progress = Instant::now();
        self.audio_baseline = player.native.statistics().audio_played_frames;
        player.native.pause(false);
    }
    fn microphone_control(
        &mut self,
        service: &super::super::SessionService,
        muted: bool,
    ) -> AppResult<()> {
        service.with_domain(|domain| {
            if !self.microphone_setup {
                domain.send_control(ControlCommand::ConnectMicrophone)?;
            }
            domain.send_control(ControlCommand::SetMicrophoneMuted(muted))?;
            domain.reset_microphone_history()?;
            Ok(())
        })?;
        self.microphone_setup = true;
        self.microphone_echo = Some(muted);
        if muted {
            self.encoder = None;
        }
        Ok(())
    }
    fn action(
        &mut self,
        service: &super::super::SessionService,
        player: &Player,
        action: PlayerAction,
    ) -> AppResult<()> {
        match action {
            PlayerAction::SubmitPin { pin } => {
                service.with_domain(|domain| domain.submit_control_login_pin(pin))?;
            }
            PlayerAction::SetKeyboardText { text } => {
                service.with_domain(|domain| {
                    domain.send_control(ControlCommand::SetKeyboardText(text))
                })?;
            }
            PlayerAction::CloseKeyboard { accept } => {
                service.with_domain(|domain| {
                    domain.send_control(ControlCommand::CloseKeyboard { accept })
                })?;
            }
            PlayerAction::SetMicrophoneMuted { muted } => {
                self.set_microphone(service, player, muted)?;
            }
            PlayerAction::GoHome => {
                service.with_domain(|domain| domain.send_control(ControlCommand::GoHome))?;
            }
            PlayerAction::RequestIdr => {
                service.with_domain(|domain| {
                    domain.send_media_command(psengine_takion::media::MediaCommand::Message {
                        channel: 2,
                        message: psengine_takion::protocol::Message::IdrRequest,
                    })
                })?;
            }
            PlayerAction::Pause => {
                service
                    .app_handle
                    .state::<crate::AppState>()
                    .controllers
                    .host
                    .media(self.snapshot.generation, false);
                service
                    .app_handle
                    .state::<crate::AppState>()
                    .controllers
                    .host
                    .route(self.snapshot.generation, false);
                let _ = service
                    .with_domain(|domain| domain.update_input(app_input::InputState::default()));
                self.preparing.take();
                service
                    .app_handle
                    .state::<crate::AppState>()
                    .controllers
                    .host
                    .microphone(self.snapshot.generation, true);
                player.native.pause(true);
                let _ = self.awake.update(false);
                service.with_domain(|domain| Ok(domain.disconnect()))?;
                self.paused = true;
                self.first_deadline = None;
                self.retry_at = None;
                self.microphone_setup = false;
                self.encoder = None;
                self.voice.reset();
                self.snapshot.microphone_pending = false;
                self.microphone_deadline = None;
            }
            PlayerAction::Resume | PlayerAction::Retry => {
                self.generation(service, player);
                self.snapshot.retry_attempts = 0;
                self.retry_at = None;
                if self.paused {
                    self.paused = false;
                    self.connect(service, super::direct::Connection::Start)?;
                } else {
                    self.connect(service, super::direct::Connection::Resume)?;
                }
            }
            PlayerAction::Fullscreen => {
                player
                    .window
                    .set_fullscreen(!player.window.is_fullscreen()?)?;
            }
            PlayerAction::Stop { put_to_sleep } => {
                player.sleep.store(put_to_sleep, Ordering::Release);
                player.stop.store(true, Ordering::Release);
            }
        }
        Ok(())
    }
    fn tick(&mut self, service: &super::super::SessionService, player: &Player) -> AppResult<()> {
        if !self.started {
            let host_id = self
                .snapshot
                .host_id
                .as_deref()
                .ok_or_else(|| AppError::Internal("串流主机缺失".into()))?;
            let host = service
                .repository
                .get_host_by_id(host_id)
                .map_err(|_| AppError::NotFound(host_id.into()))?;
            let platform = host
                .registration_record
                .as_ref()
                .and_then(|record| record.target.as_ref())
                .map(|target| target.profile.platform())
                .unwrap_or(host.platform);
            service.with_domain(|domain| {
                domain.configure_media_engine(Box::new(
                    psengine_takion::media::LanMediaEngine::with_config(
                        self.snapshot.config.network(),
                    ),
                ))?;
                domain.configure_control(self.snapshot.config.control(platform))?;
                domain.configure_media(self.snapshot.config.video())
            })?;
            self.connect(service, super::direct::Connection::Start)?;
            self.started = true;
            self.microphone_intent = !self.snapshot.config.start_mic_unmuted;
        }
        let previous_phase = self.snapshot.phase;
        for _ in 0..64 {
            let Ok(command) = self.receiver.try_recv() else {
                break;
            };
            if command.generation != self.snapshot.generation {
                self.warning("操作所属的串流代次已更新");
                continue;
            }
            let action_name = command.action.name();
            let result = self.action(service, player, command.action);
            logging::action_result(command.generation, action_name, &result);
            if let Err(error) = result {
                self.warning(error);
            }
        }
        if !self.poll_connection(service)? {
            service
                .app_handle
                .state::<crate::AppState>()
                .controllers
                .host
                .route(self.snapshot.generation, false);
            return Ok(());
        }
        // 原生拒绝先清理共享引擎队列，再取得下一批完整媒体单元。
        self.native_events(service, player)?;
        let (protocol, pin, info, events, media, rtt, dropped) = service.with_domain(|domain| {
            // 与 iOS 一致，格式就绪后消费；队列内的新 StreamInfo 先更新当前配置。
            let media = if domain.media_stream_info().is_some() {
                domain.drain_media_packets(128)
            } else {
                Vec::new()
            };
            Ok((
                domain.snapshot(),
                domain.pending_console_login_pin(),
                domain.media_stream_info().cloned(),
                domain.drain_control_events(),
                media,
                domain
                    .media_probe_result()
                    .map(|probe| probe.rtt.as_secs_f64() * 1000.),
                domain.media_dropped_packets(),
            ))
        })?;
        self.snapshot.login_pin_incorrect = pin;
        if pin.is_some() && !self.saved_pin_attempted {
            self.saved_pin_attempted = true;
            // 每次连接代次只尝试一次；主机拒绝后交回手动 PIN 输入。
            if pin == Some(false) {
                if let Some(host_id) = self.snapshot.host_id.as_deref() {
                    match crate::mods::hosts::pin::read(host_id) {
                        Ok(Some(saved)) => {
                            self.action(
                                service,
                                player,
                                PlayerAction::SubmitPin {
                                    pin: saved.to_string(),
                                },
                            )?;
                        }
                        Ok(None) => {}
                        Err(error) => self.warning(error),
                    }
                }
            }
        }
        self.snapshot.rtt_ms = rtt;
        self.snapshot.dropped_packets = dropped;
        if protocol.control_ready && !self.microphone_setup && !self.paused {
            self.microphone_control(service, self.snapshot.microphone_muted)?;
        }
        for event in events {
            match event.event {
                ControlEvent::KeyboardOpened { text }
                | ControlEvent::KeyboardTextChanged { text, .. } => {
                    self.snapshot.keyboard_text = Some(text)
                }
                ControlEvent::KeyboardClosed => self.snapshot.keyboard_text = None,
                ControlEvent::DisplayProhibited(prohibited) => {
                    self.snapshot.display_prohibited = prohibited;
                    player.native.prohibit_display(prohibited);
                }
                ControlEvent::MicrophoneMuted(muted) => {
                    if self.microphone_echo == Some(muted) {
                        self.microphone_echo = None;
                    } else if self.microphone_echo.is_none()
                        && !self.snapshot.microphone_pending
                        && muted
                    {
                        self.set_microphone(service, player, true)?;
                    }
                }
                ControlEvent::CommandRejected { message, .. }
                | ControlEvent::ProtocolWarning { message, .. } => self.warning(message),
                _ => {}
            }
        }
        let controllers = service
            .app_handle
            .state::<crate::AppState>()
            .controllers
            .clone();
        let ready = protocol.phase == app_core::SessionPhase::Streaming
            && !self.paused
            && pin.is_none()
            && self.snapshot.keyboard_text.is_none();
        controllers.host.active(
            service
                .app_handle
                .windows()
                .values()
                .any(|w| w.is_focused().unwrap_or(false)),
        );
        controllers.host.route(
            self.snapshot.generation,
            ready
                && (player.window.is_focused().unwrap_or(false)
                    || controllers.host.snapshot().config.background),
        );
        controllers.host.media(
            self.snapshot.generation,
            protocol.phase == app_core::SessionPhase::Streaming && !self.paused && pin.is_none(),
        );
        let previous_controller = self
            .automatic_audio
            .microphone
            .controller()
            .map(str::to_owned);
        let route_changed = if self.paused {
            false
        } else {
            self.sync_audio_route(&controllers.host, player)?
        };
        if !self.paused && (self.microphone_generation != self.snapshot.generation || route_changed)
        {
            let lost_controller = previous_controller.is_some()
                && self.automatic_audio.microphone.controller().is_none();
            self.set_microphone(service, player, self.microphone_intent || lost_controller)?;
            if lost_controller {
                self.warning("手柄连接已断开，麦克风保持静音");
            }
        }
        if protocol.phase != app_core::SessionPhase::Streaming
            && self.snapshot.microphone_pending
            && !self.paused
        {
            self.microphone_deadline = Some(
                Instant::now()
                    + Duration::from_secs(if self.bluetooth_microphone.is_some() {
                        3
                    } else {
                        15
                    }),
            );
        }
        if self
            .microphone_deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            self.set_microphone(service, player, true)?;
            self.warning("麦克风采集超时，请检查手柄连接、录音源与系统权限");
        }
        if controllers
            .host
            .microphone_toggles(self.snapshot.generation)
            % 2
            == 1
            && !self.paused
        {
            self.action(
                service,
                player,
                PlayerAction::SetMicrophoneMuted {
                    muted: !self.microphone_intent,
                },
            )?;
        }
        if controllers.host.menu() {
            use tauri::Emitter;
            let _ = service
                .app_handle
                .emit("controllerMenu", serde_json::json!({}));
            if let Some(main) = service.app_handle.get_webview_window("main") {
                let _ = main.show();
                let _ = main.unminimize();
                let _ = main.set_focus();
            }
        }
        for _ in 0..16 {
            let Some(input) = controllers.host.next() else {
                break;
            };
            if service
                .with_domain(|domain| domain.update_input(input.clone()))
                .is_err()
            {
                controllers.host.retry(input);
                break;
            }
        }
        self.consume_media(service, player, info, media)?;
        let native_pcm = player.native.microphone_pcm();
        let mut pcm = if self.bluetooth_microphone.is_some() {
            controllers.host.microphone_pcm(self.snapshot.generation)
        } else {
            native_pcm
        };
        if self.snapshot.microphone_pending
            && !self.microphone_intent
            && !self.automatic_audio.microphone.blocked()
            && !pcm.is_empty()
        {
            self.microphone_ready(service, player, false)?;
        }
        if !self.paused && !self.snapshot.microphone_muted && !pcm.is_empty() {
            self.microphone_deadline = Some(Instant::now() + Duration::from_secs(3));
        }
        if !self.paused
            && protocol.control_ready
            && self.microphone_setup
            && !self.snapshot.microphone_muted
        {
            pcm = self.process_microphone(&controllers.host, pcm)?;
        }
        for pcm in pcm {
            if !self.paused
                && protocol.control_ready
                && self.microphone_setup
                && !self.snapshot.microphone_muted
            {
                self.microphone_deadline = Some(Instant::now() + Duration::from_secs(3));
                if self.encoder.is_none() {
                    self.encoder = Some(MicrophoneEncoder::new().map_err(AppError::Internal)?);
                }
                let unit = self
                    .encoder
                    .as_mut()
                    .unwrap()
                    .encode(&pcm)
                    .map_err(AppError::Internal)?;
                service.with_domain(|domain| domain.send_encoded_microphone(unit))?;
            }
        }
        let now = Instant::now();
        if self.paused {
            self.snapshot.phase = PlaybackPhase::Paused;
        } else if protocol.phase == app_core::SessionPhase::Error && protocol.recovery.interrupted {
            if self.snapshot.retry_attempts >= 3 {
                return Err(AppError::Internal(
                    protocol
                        .message
                        .unwrap_or_else(|| "串流恢复次数已耗尽".into()),
                ));
            }
            self.snapshot.phase = PlaybackPhase::Recovering;
            if self.retry_at.is_none() {
                player.native.pause(true);
                self.retry_at = Some(now + Duration::from_secs(1 << self.snapshot.retry_attempts));
            }
            if self.retry_at.is_some_and(|at| now >= at) {
                self.snapshot.retry_attempts += 1;
                self.retry_at = None;
                self.generation(service, player);
                if let Err(error) = self.connect(service, super::direct::Connection::Resume) {
                    self.warning(error);
                }
            }
        } else if protocol.phase == app_core::SessionPhase::Error {
            return Err(AppError::Internal(
                protocol.message.unwrap_or_else(|| "会话已终结".into()),
            ));
        } else if pin.is_some() {
            self.snapshot.phase = PlaybackPhase::AwaitingPin;
            self.first_deadline = None;
        } else if protocol.phase == app_core::SessionPhase::Streaming {
            self.snapshot.phase = if self.snapshot.first_media {
                PlaybackPhase::Playing
            } else {
                PlaybackPhase::Buffering
            };
        } else {
            self.snapshot.phase = PlaybackPhase::Connecting;
        }
        if now >= self.next_publication || self.snapshot.phase != previous_phase {
            let stats = player.native.statistics();
            if (self.snapshot.config.mode != MediaMode::AudioOnly
                && stats.presented > self.snapshot.statistics.presented)
                || (self.snapshot.config.mode == MediaMode::AudioOnly
                    && stats.audio_played_frames > self.snapshot.statistics.audio_played_frames)
            {
                self.last_progress = now;
            }
            if self.snapshot.config.mode == MediaMode::AudioOnly
                && stats.audio_played_frames > self.audio_baseline
            {
                self.snapshot.first_media = true;
            }
            self.snapshot.statistics = stats;
            self.snapshot.counters = self.packets.counters;
            if now.duration_since(self.bitrate_start) >= Duration::from_secs(1) {
                self.snapshot.bitrate_kbps =
                    (self.packets.counters.video_bytes - self.bitrate_bytes) as f64 * 8.
                        / now.duration_since(self.bitrate_start).as_secs_f64()
                        / 1000.;
                self.bitrate_bytes = self.packets.counters.video_bytes;
                self.bitrate_start = now;
            }
            self.surface_active = !player.window.is_minimized().unwrap_or(false)
                && player.window.is_visible().unwrap_or(false);
            let settings = service
                .app_handle
                .state::<crate::AppState>()
                .settings
                .get_snapshot();
            if !self.surface_active && !self.paused && self.snapshot.first_media {
                match settings.suspend_action.as_str() {
                    "pauseOnly" => {
                        self.action(service, player, PlayerAction::Pause)?;
                        self.background_paused = true;
                    }
                    "disconnectAndSleep" => {
                        self.action(service, player, PlayerAction::Stop { put_to_sleep: true })?
                    }
                    _ => self.action(
                        service,
                        player,
                        PlayerAction::Stop {
                            put_to_sleep: false,
                        },
                    )?,
                }
            } else if self.surface_active && self.background_paused {
                self.background_paused = false;
                self.action(service, player, PlayerAction::Resume)?;
            }
            if let Err(error) = self.awake.update(
                settings.keep_screen_awake
                    && protocol.phase == app_core::SessionPhase::Streaming
                    && !self.paused
                    && self.snapshot.first_media
                    && self.surface_active,
            ) {
                self.warning(error);
            }
            self.next_publication = now + Duration::from_millis(250);
            service
                .player
                .publish(&service.app_handle, self.snapshot.clone());
        }
        let display_active = self.snapshot.config.mode == MediaMode::AudioOnly
            || !self.snapshot.display_prohibited && self.surface_active;
        if protocol.phase == app_core::SessionPhase::Streaming
            && display_active
            && !self.paused
            && pin.is_none()
        {
            if self.snapshot.first_media {
                self.first_deadline = None;
                self.snapshot.retry_attempts = 0;
                self.retry_at = None;
                if now.duration_since(self.last_progress) > Duration::from_secs(10) {
                    if self.stall_recoveries >= 3 {
                        return Err(AppError::Internal("媒体呈现停滞恢复次数已耗尽".into()));
                    }
                    self.stall_recoveries += 1;
                    logging::stalled(self.snapshot.generation, self.stall_recoveries);
                    service.with_domain(|domain| {
                        domain.report_transport_interruption("媒体呈现持续停滞超过 10 秒".into())
                    })?;
                    self.last_progress = now;
                }
            } else if now
                >= *self
                    .first_deadline
                    .get_or_insert(now + Duration::from_secs(10))
            {
                return Err(AppError::Internal(
                    "媒体就绪后等待首帧或声音超过 10 秒".into(),
                ));
            }
        } else {
            self.first_deadline = None;
            self.last_progress = now;
        }
        Ok(())
    }
}

impl super::super::SessionService {
    pub fn spawn_media_event_pump(self: &Arc<Self>) -> Option<app_core::BackgroundTask> {
        if self.media_pump_started.swap(true, Ordering::AcqRel) {
            return None;
        }
        let service = Arc::downgrade(self);
        Some(app_core::BackgroundTask::spawn(move |cancellation| {
            while !cancellation.is_cancelled() {
                let Some(service) = service.upgrade() else {
                    break;
                };
                let Some(player) = service.player.active() else {
                    if cancellation.wait_cancelled(Duration::from_millis(100)) {
                        break;
                    };
                    continue;
                };
                if player.stop.load(Ordering::Acquire) {
                    service.finish_player(&player, None);
                    continue;
                }
                let result = player
                    .state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .tick(&service, &player);
                if let Err(error) = result {
                    service.finish_player(&player, Some(error.to_string()));
                }
                if cancellation.wait_cancelled(Duration::from_millis(4)) {
                    break;
                }
            }
            if let Some(service) = service.upgrade() {
                if let Some(player) = service.player.active() {
                    service.finish_player(&player, None);
                }
            }
        }))
    }
    fn finish_player(&self, player: &Arc<Player>, error: Option<String>) {
        logging::ended(
            player
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .snapshot
                .generation,
            error.as_deref(),
        );
        player.native.pause(true);
        let preparation = {
            let mut state = player.state.lock().unwrap_or_else(|e| e.into_inner());
            state.snapshot.phase = PlaybackPhase::Stopping;
            state.voice.reset();
            state.encoder = None;
            let _ = state.awake.update(false);
            state.snapshot.error = error.clone();
            self.player
                .publish(&self.app_handle, state.snapshot.clone());
            state.preparing.take()
        };
        drop(preparation);
        if player.sleep.load(Ordering::Acquire) {
            if let Err(error) =
                self.with_domain(|domain| domain.send_control(ControlCommand::Standby))
            {
                log::warn!("主机待机请求：{error}");
            }
            let deadline = Instant::now() + Duration::from_millis(350);
            while Instant::now() < deadline {
                let submitted = self
                    .with_domain(|domain| {
                        domain.poll_control_signal()?;
                        Ok(domain
                            .drain_control_events()
                            .iter()
                            .any(|event| matches!(event.event, ControlEvent::StandbySubmitted)))
                    })
                    .unwrap_or(false);
                if submitted {
                    break;
                }
                std::thread::sleep(Duration::from_millis(4));
            }
        }
        self.app_handle
            .state::<crate::AppState>()
            .controllers
            .host
            .route(0, false);
        let _ = self.with_domain(|domain| domain.update_input(app_input::InputState::default()));
        self.shutdown_control();
        self.emit_snapshot(self.get_snapshot());
        {
            let mut state = player.state.lock().unwrap_or_else(|e| e.into_inner());
            state.snapshot.phase = if error.is_some() {
                PlaybackPhase::Failed
            } else {
                PlaybackPhase::Ended
            };
            self.player
                .publish(&self.app_handle, state.snapshot.clone());
        }
        let mut active = self.player.active.lock().unwrap_or_else(|e| e.into_inner());
        if active
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, player))
        {
            active.take();
        }
    }
}
