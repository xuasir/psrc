use super::*;
impl PlayerState {
    pub(super) fn set_microphone(
        &mut self,
        service: &super::super::super::SessionService,
        player: &Player,
        muted: bool,
    ) -> AppResult<()> {
        let controllers = service
            .app_handle
            .state::<crate::AppState>()
            .controllers
            .clone();
        self.microphone_intent = muted;
        self.bluetooth_microphone = self.automatic_audio.microphone.bluetooth();
        self.microphone_generation = self.snapshot.generation;
        self.encoder = None;
        self.voice.reset();
        controllers.host.microphone(self.snapshot.generation, true);
        controllers.host.microphone_pcm(self.snapshot.generation);
        // 切换录音源时复用主线历史复位，旧采集帧始终先释放。
        if self.microphone_setup {
            service.with_domain(|domain| domain.reset_microphone_history())?;
        }
        player.native.microphone_pcm();
        player.native.microphone(true);
        self.snapshot.microphone_muted = true;
        if muted || self.automatic_audio.microphone.blocked() {
            self.microphone_ready(service, player, true)?;
            // 自动匹配等待期间保留原静音意图，设备就绪后再按同一意图开麦。
            self.microphone_intent = muted;
            return Ok(());
        }
        controllers.host.microphone(self.snapshot.generation, false);
        if self.bluetooth_microphone.is_some() {
            self.snapshot.microphone_pending = true;
            self.microphone_deadline = Some(Instant::now() + Duration::from_secs(3));
        } else {
            self.snapshot.microphone_pending = true;
            self.microphone_deadline = Some(Instant::now() + Duration::from_secs(15));
            player.native.microphone(false);
        }
        Ok(())
    }
    pub(super) fn microphone_ready(
        &mut self,
        service: &super::super::super::SessionService,
        player: &Player,
        muted: bool,
    ) -> AppResult<()> {
        self.snapshot.microphone_pending = false;
        self.microphone_deadline = if muted {
            None
        } else {
            Some(Instant::now() + Duration::from_secs(3))
        };
        self.snapshot.microphone_muted = muted;
        self.microphone_intent = muted;
        let controllers = service
            .app_handle
            .state::<crate::AppState>()
            .controllers
            .clone();
        controllers
            .host
            .microphone(self.snapshot.generation, muted || self.paused);
        // 原生输入重建或蓝牙新录音开始时，编码历史沿当前源重新建立。
        self.encoder = None;
        self.voice.reset();
        self.voice
            .configure(!muted && self.snapshot.config.voice_processing)
            .map_err(AppError::Internal)?;
        if !self.paused && service.with_domain(|domain| Ok(domain.snapshot().control_ready))? {
            if let Err(error) = self.microphone_control(service, muted) {
                controllers.host.microphone(self.snapshot.generation, true);
                player.native.microphone(true);
                self.snapshot.microphone_muted = true;
                self.microphone_intent = true;
                self.voice.reset();
                self.warning(error);
            }
        }
        Ok(())
    }
    pub(super) fn process_microphone(
        &mut self,
        host: &app_input::host::Host,
        mut frames: Vec<[f32; 480]>,
    ) -> AppResult<Vec<[f32; 480]>> {
        self.voice
            .configure(self.snapshot.config.voice_processing)
            .map_err(AppError::Internal)?;
        let gain = match &self.automatic_audio.microphone {
            MicrophoneRoute::Controller { gain, .. } => f32::from_bits(*gain),
            _ => 1.,
        };
        let now = Instant::now();
        let start = now
            .checked_sub(Duration::from_millis(frames.len() as u64 * 10))
            .unwrap_or(now);
        for (index, frame) in frames.iter_mut().enumerate() {
            *frame = self
                .voice
                .process(
                    frame,
                    gain,
                    start + Duration::from_millis(index as u64 * 10),
                )
                .map_err(AppError::Internal)?;
        }
        host.observe_microphone(self.snapshot.generation, &frames);
        Ok(frames)
    }
}
