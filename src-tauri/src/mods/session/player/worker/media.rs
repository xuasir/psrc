use super::*;
use psengine_takion::{media::MediaEvent, protocol::StreamInfo};
use psrc_media::diagnostics::Event;

impl PlayerState {
    pub(super) fn native_events(
        &mut self,
        service: &super::super::super::SessionService,
        player: &Player,
    ) -> AppResult<bool> {
        let mut rejected = false;
        for event in player.native.events() {
            logging::native_event(self.snapshot.generation, &event);
            match event {
                Event::Presented(generation)
                    if generation == self.snapshot.generation && !self.paused =>
                {
                    self.snapshot.first_media = true;
                    self.last_progress = Instant::now();
                }
                Event::DecoderRejected { generation, frame }
                    if generation == self.snapshot.generation && !self.paused =>
                {
                    service.with_domain(|domain| domain.report_video_decode_rejection(frame))?;
                    rejected = true;
                }
                Event::Failed {
                    generation,
                    message,
                } if generation == self.snapshot.generation => {
                    return Err(AppError::Internal(message));
                }
                Event::Warning(message) => self.warning(message),
                Event::MicrophoneMuted(true)
                    if self.bluetooth_microphone.is_none()
                        && !self.snapshot.microphone_pending
                        && !self.snapshot.microphone_muted =>
                {
                    self.set_microphone(service, player, true)?;
                }
                _ => {}
            }
        }
        Ok(rejected)
    }

    pub(super) fn consume_media(
        &mut self,
        service: &super::super::super::SessionService,
        player: &Player,
        info: Option<StreamInfo>,
        media: Vec<MediaEvent>,
    ) -> AppResult<()> {
        if self.paused {
            return Ok(());
        }
        if let Some(info) = info {
            let packets = self
                .packets
                .configure(&info, self.snapshot.generation)
                .map_err(AppError::Internal)?;
            if packets
                .iter()
                .any(|packet| packet.kind == psrc_media::packets::AUDIO_CONFIG)
            {
                self.voice.reset();
                self.voice
                    .configure(
                        !self.snapshot.microphone_muted && self.snapshot.config.voice_processing,
                    )
                    .map_err(AppError::Internal)?;
                logging::audio_negotiation(self.snapshot.generation, &info, &self.snapshot.config);
            }
            for packet in packets {
                player.native.consume(packet);
            }
        }
        let mut discard_video = false;
        for event in media {
            let controllers = service
                .app_handle
                .state::<crate::AppState>()
                .controllers
                .clone();
            match &event {
                MediaEvent::Device(feedback) => controllers
                    .host
                    .feedback(self.snapshot.generation, feedback),
                MediaEvent::Encoded(psengine_stream::StreamEvent::Audio(unit))
                    if unit.kind == psengine_stream::AudioKind::Haptics =>
                {
                    controllers
                        .host
                        .haptics(self.snapshot.generation, &unit.data)
                }
                _ => {}
            }
            // 与 iOS 队列清理一致，拒绝反馈先于后续视频提交，音频与配置继续消费。
            discard_video |= self.native_events(service, player)?;
            if discard_video
                && matches!(
                    event,
                    MediaEvent::Encoded(psengine_stream::StreamEvent::Video(_))
                )
            {
                continue;
            }
            for packet in self
                .packets
                .consume(event, self.snapshot.generation)
                .map_err(AppError::Internal)?
            {
                if packet.kind == psrc_media::packets::EVENT {
                    if let Ok(value) =
                        serde_json::from_slice::<serde_json::Value>(packet.metadata.as_bytes())
                    {
                        logging::recovery(self.snapshot.generation, &value);
                        logging::audio_channel(self.snapshot.generation, &value);
                        if let Some(message) = value["message"].as_str() {
                            self.warning(message);
                        }
                    }
                } else if !matches!(
                    packet.kind,
                    psrc_media::packets::CONTROLLER | psrc_media::packets::HAPTICS
                ) {
                    if packet.kind == psrc_media::packets::AUDIO {
                        if let Ok(metadata) =
                            serde_json::from_slice::<serde_json::Value>(packet.metadata.as_bytes())
                        {
                            let channels = metadata["channels"].as_u64().unwrap_or(0) as u8;
                            let rate = metadata["rate"].as_u64().unwrap_or(0) as u32;
                            let system_gain = if self.snapshot.config.audio_muted {
                                0.
                            } else {
                                self.snapshot.config.volume as f32
                            };
                            let gain = if self.automatic_audio.headset {
                                system_gain * controllers.host.snapshot().config.speaker_volume
                            } else {
                                system_gain
                            };
                            self.voice
                                .playback(
                                    &packet.data,
                                    channels,
                                    rate,
                                    gain,
                                    Instant::now(),
                                    Duration::from_millis(
                                        self.snapshot.config.audio_buffer_ms as u64,
                                    ),
                                )
                                .map_err(AppError::Internal)?;
                            controllers.host.speaker(
                                self.snapshot.generation,
                                &packet.data,
                                channels,
                                rate,
                                true,
                                system_gain,
                            );
                        }
                    }
                    player.native.consume(packet);
                }
            }
        }
        self.native_events(service, player)?;
        Ok(())
    }
}
