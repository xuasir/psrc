use crate::InputState;
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Config {
    pub mapping: [u8; 18],
    pub deadzone: f32,
    pub swap_cross_circle: bool,
    pub gyro: bool,
    pub motion_fusion: bool,
    pub background: bool,
    pub rumble: f32,
    pub adaptive_triggers: bool,
    pub enhanced_haptics: bool,
    pub menu_combo: u32,
    pub dpad_touch: bool,
    pub dpad_touch_combo: u32,
    pub speaker_volume: f32,
    pub speaker_preamp: u8,
    pub microphone_gain: f32,
    pub edge_mapping: [u8; 4],
}
impl Default for Config {
    fn default() -> Self {
        Self {
            mapping: std::array::from_fn(|i| i as u8),
            deadzone: 0.08,
            swap_cross_circle: false,
            gyro: true,
            motion_fusion: false,
            background: false,
            rumble: 1.,
            adaptive_triggers: true,
            enhanced_haptics: true,
            menu_combo: (1 << 8) | (1 << 9) | (1 << 10) | (1 << 11),
            dpad_touch: false,
            dpad_touch_combo: (1 << 8) | (1 << 9) | (1 << 6),
            speaker_volume: 1.,
            speaker_preamp: 2,
            microphone_gain: 1.,
            edge_mapping: [255; 4],
        }
    }
}
impl Config {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.mapping.iter().any(|v| *v >= 18)
            || self.menu_combo >> 18 != 0
            || self.dpad_touch_combo >> 18 != 0
            || !self.deadzone.is_finite()
            || !(0.0..=0.5).contains(&self.deadzone)
            || !self.rumble.is_finite()
            || !(0.0..=1.0).contains(&self.rumble)
            || !self.speaker_volume.is_finite()
            || !(0.0..=1.0).contains(&self.speaker_volume)
            || self.speaker_preamp > 7
            || !self.microphone_gain.is_finite()
            || !(0.0..=2.0).contains(&self.microphone_gain)
            || self.edge_mapping.iter().any(|v| *v != 255 && *v >= 18)
        {
            return Err("invalid_controller_config");
        }
        Ok(())
    }
    pub fn apply(&self, raw: &InputState) -> InputState {
        let mut out = raw.clone();
        out.buttons = 0;
        out.triggers = [0; 2];
        // 先合并各源的目标值，保留多对一映射的按住/模拟强度。
        for source in 0..18 {
            let value = if source < 16 {
                if raw.buttons & (1 << source) != 0 {
                    255
                } else {
                    0
                }
            } else {
                raw.triggers[source - 16]
            };
            let mut target = self.mapping[source] as usize;
            if self.swap_cross_circle && self.mapping[source] as usize == source && target < 2 {
                target ^= 1;
            }
            if target < 16 {
                if value > 0 {
                    out.buttons |= 1 << target;
                }
            } else {
                out.triggers[target - 16] = out.triggers[target - 16].max(value);
            }
        }
        for pair in out.sticks.chunks_exact_mut(2) {
            let x = pair[0] as f32 / 32768.;
            let y = pair[1] as f32 / 32768.;
            let length = (x * x + y * y).sqrt();
            let scale = if length <= self.deadzone {
                0.
            } else {
                ((length - self.deadzone) / (1. - self.deadzone)).min(1.) / length
            };
            pair[0] = (x * scale * 32767.).round() as i16;
            pair[1] = (y * scale * 32767.).round() as i16;
        }
        if !self.gyro {
            let neutral = InputState::default();
            out.gyro = neutral.gyro;
            out.accel = neutral.accel;
            out.orientation = neutral.orientation;
        }
        if self.dpad_touch && out.touches.iter().all(Option::is_none) {
            let b = out.buttons;
            if b & 0xf0 != 0 {
                let x = 960
                    + if b & (1 << 5) != 0 {
                        600
                    } else if b & (1 << 4) != 0 {
                        -600
                    } else {
                        0
                    };
                let y = 471
                    + if b & (1 << 7) != 0 {
                        300
                    } else if b & (1 << 6) != 0 {
                        -300
                    } else {
                        0
                    };
                out.touches[0] = Some(crate::Touch {
                    id: 126,
                    x: x as u16,
                    y: y as u16,
                });
                out.buttons &= !0xf0;
            }
        }
        out
    }
}

pub struct Router {
    motion: crate::motion::Motion,
    pub config: Config,
    pub raw: InputState,
    pub generation: u64,
    pub enabled: bool,
    pending: VecDeque<InputState>,
    held_buttons: u16,
    held_triggers: [bool; 2],
    held_sticks: [bool; 2],
    held_touches: [bool; 2],
    extra_buttons: u8,
    held_extra: u8,
    last_received: Option<Instant>,
    menu_held: bool,
    menu_requested: bool,
    touch_combo_held: bool,
    touch_enabled: bool,
    pub overflows: u64,
}
impl Default for Router {
    fn default() -> Self {
        Self {
            motion: crate::motion::Motion::default(),
            config: Config::default(),
            raw: InputState::default(),
            generation: 0,
            enabled: false,
            pending: VecDeque::new(),
            held_buttons: 0,
            held_triggers: [false; 2],
            held_sticks: [false; 2],
            held_touches: [false; 2],
            extra_buttons: 0,
            held_extra: 0,
            last_received: None,
            menu_held: false,
            menu_requested: false,
            touch_combo_held: false,
            touch_enabled: false,
            overflows: 0,
        }
    }
}
impl Router {
    pub fn configure(&mut self, config: Config) -> Result<(), &'static str> {
        config.validate()?;
        self.release();
        self.motion.reset();
        self.touch_enabled = config.dpad_touch;
        self.config = config;
        self.block_held();
        Ok(())
    }
    fn block_held(&mut self) {
        self.held_buttons = self.raw.buttons;
        self.held_triggers = self.raw.triggers.map(|v| v > 0);
        self.held_sticks = std::array::from_fn(|i| {
            self.raw.sticks[i * 2..i * 2 + 2]
                .iter()
                .any(|v| v.abs_diff(0) > 3000)
        });
        self.held_touches = self.raw.touches.map(|v| v.is_some());
        self.held_extra = self.extra_buttons;
    }
    pub fn route(&mut self, generation: u64, enabled: bool) {
        if self.generation != generation || self.enabled != enabled {
            if self.generation != generation {
                self.motion.reset();
            }
            self.release();
            self.block_held();
            self.generation = generation;
            self.enabled = enabled;
        }
    }
    pub fn release(&mut self) {
        self.pending.clear();
        self.pending.push_back(InputState::default());
    }
    pub fn handoff(&mut self, raw: InputState) {
        self.handoff_with_extra(raw, 0);
    }
    pub fn handoff_with_extra(&mut self, raw: InputState, extra: u8) {
        self.motion.reset();
        self.raw = raw;
        self.extra_buttons = extra;
        self.last_received = None;
        self.menu_requested = false;
        self.block_held();
        self.release();
    }
    pub fn disconnect(&mut self) {
        self.motion.reset();
        self.raw = InputState::default();
        self.extra_buttons = 0;
        self.last_received = None;
        self.menu_held = false;
        self.block_held();
        self.release();
    }
    pub fn reset_motion(&mut self) {
        self.motion.reset();
        self.raw.orientation = [0., 0., 0., 1.];
        for state in &mut self.pending {
            state.orientation = self.raw.orientation;
        }
    }
    pub fn submit(&mut self, raw: InputState, now: Instant) -> Result<(), &'static str> {
        self.submit_with_extra(raw, 0, now)
    }
    pub fn submit_with_extra(
        &mut self,
        mut raw: InputState,
        extra: u8,
        now: Instant,
    ) -> Result<(), &'static str> {
        raw.validate().map_err(|_| "invalid_controller_state")?;
        self.extra_buttons = extra & 15;
        if self.config.gyro && self.config.motion_fusion {
            raw.orientation = self.motion.update(raw.gyro, raw.accel, now);
        }
        self.last_received = Some(now);
        self.raw = raw.clone();
        let combo = self.config.menu_combo;
        let pressed = raw.buttons as u32
            | if raw.triggers[0] > 64 { 1 << 16 } else { 0 }
            | if raw.triggers[1] > 64 { 1 << 17 } else { 0 };
        let menu = combo != 0 && pressed & combo == combo;
        if self.enabled && menu && !self.menu_held {
            self.menu_requested = true;
        }
        self.menu_held = menu;
        let touch_combo = self.config.dpad_touch_combo;
        let touch_held = touch_combo != 0 && pressed & touch_combo == touch_combo;
        if self.enabled && touch_held && !self.touch_combo_held {
            self.touch_enabled = !self.touch_enabled;
        }
        self.touch_combo_held = touch_held;
        if !self.enabled {
            return Ok(());
        }
        self.held_buttons &= raw.buttons;
        let mut filtered = raw;
        filtered.buttons &= !self.held_buttons;
        if menu {
            filtered.buttons &= !(combo as u16);
            for i in 0..2 {
                if combo & (1 << (16 + i)) != 0 {
                    filtered.triggers[i] = 0;
                }
            }
        }
        for i in 0..2 {
            self.held_triggers[i] &= filtered.triggers[i] > 0;
            if self.held_triggers[i] {
                filtered.triggers[i] = 0;
            }
            self.held_sticks[i] &= filtered.sticks[i * 2..i * 2 + 2]
                .iter()
                .any(|v| v.abs_diff(0) > 3000);
            if self.held_sticks[i] {
                filtered.sticks[i * 2..i * 2 + 2].fill(0);
            }
            self.held_touches[i] &= filtered.touches[i].is_some();
            if self.held_touches[i] {
                filtered.touches[i] = None;
            }
        }
        if touch_held {
            filtered.buttons &= !(touch_combo as u16);
            for i in 0..2 {
                if touch_combo & (1 << (16 + i)) != 0 {
                    filtered.triggers[i] = 0;
                }
            }
        }
        let mut config = self.config.clone();
        config.dpad_touch = self.touch_enabled;
        let mut mapped = config.apply(&filtered);
        // Edge 扩展键直接映射到协议标准键位，并参与交接时的按住屏蔽。
        self.held_extra &= self.extra_buttons;
        for (bit, target) in config.edge_mapping.iter().copied().enumerate() {
            if self.extra_buttons & !self.held_extra & (1 << bit) != 0 {
                match target {
                    0..=15 => mapped.buttons |= 1 << target,
                    16..=17 => mapped.triggers[(target - 16) as usize] = 255,
                    _ => {}
                }
            }
        }
        if let Some(last) = self.pending.back_mut() {
            if last.buttons == mapped.buttons
                && last.triggers == mapped.triggers
                && last.touches.map(|v| v.map(|t| t.id)) == mapped.touches.map(|v| v.map(|t| t.id))
            {
                *last = mapped;
                return Ok(());
            }
        }
        if self.pending.len() >= 64 {
            self.overflows += 1;
            self.release();
            self.block_held();
            return Err("input_backpressure");
        }
        self.pending.push_back(mapped);
        Ok(())
    }
    pub fn next(&mut self, now: Instant) -> Option<InputState> {
        if self
            .last_received
            .is_some_and(|t| now.saturating_duration_since(t) >= Duration::from_millis(500))
        {
            self.disconnect();
        }
        self.pending.pop_front()
    }
    pub fn retry(&mut self, state: InputState) {
        if !self.enabled && state != InputState::default() {
            self.release();
            return;
        }
        if self.pending.len() >= 64 {
            self.overflows += 1;
            self.release();
            self.block_held();
        } else {
            self.pending.push_front(state);
        }
    }
    pub fn take_menu(&mut self) -> bool {
        std::mem::take(&mut self.menu_requested)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edge_mapping_merges_targets_and_blocks_held_paddles_after_handoff() {
        let now = Instant::now();
        let mut router = Router::default();
        let mut config = Config::default();
        config.edge_mapping = [0, 16, 255, 0];
        router.configure(config.clone()).unwrap();
        router.route(1, true);
        router.next(now);
        router
            .submit_with_extra(InputState::default(), 3, now)
            .unwrap();
        let state = router.next(now).unwrap();
        assert_eq!(state.buttons, 1);
        assert_eq!(state.triggers, [255, 0]);
        router.route(1, false);
        router.route(1, true);
        router.next(now);
        router
            .submit_with_extra(InputState::default(), 3, now)
            .unwrap();
        assert_eq!(router.next(now).unwrap(), InputState::default());
        router
            .submit_with_extra(InputState::default(), 0, now)
            .unwrap();
        router.next(now);
        router
            .submit_with_extra(
                InputState {
                    buttons: 1,
                    ..Default::default()
                },
                8,
                now,
            )
            .unwrap();
        assert_eq!(router.next(now).unwrap().buttons, 1);
        config.edge_mapping[0] = 18;
        assert!(config.validate().is_err());
        let defaults: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(defaults.edge_mapping, [255; 4]);
        assert!(serde_json::from_str::<Config>(r#"{"usbSpeaker": true}"#).is_err());
    }
    #[test]
    fn motion_fusion_and_reset_preserve_held_controls() {
        let mut router = Router::default();
        router
            .configure(Config {
                motion_fusion: true,
                ..Default::default()
            })
            .unwrap();
        router.route(1, true);
        let start = Instant::now();
        router.submit(InputState::default(), start).unwrap();
        router.next(start);
        let input = InputState {
            buttons: 1,
            gyro: [0., 1., 0.],
            accel: [0., 1., 0.],
            ..Default::default()
        };
        for i in 1..=50 {
            router
                .submit(input.clone(), start + Duration::from_millis(i * 10))
                .unwrap();
        }
        assert!(router.raw.orientation[1] > 0.2);
        router.reset_motion();
        let reset = router.next(start + Duration::from_millis(500)).unwrap();
        assert_eq!(reset.buttons, 1);
        assert_eq!(reset.gyro, input.gyro);
        assert_eq!(reset.orientation, [0., 0., 0., 1.]);
    }
    #[test]
    fn short_pulse_mapping_and_handoff_preserve_release() {
        let now = Instant::now();
        let mut r = Router::default();
        r.route(1, true);
        r.next(now);
        let mut down = InputState {
            buttons: 1,
            triggers: [128, 0],
            sticks: [20000, 0, 0, 0],
            ..Default::default()
        };
        r.submit(down.clone(), now).unwrap();
        r.submit(InputState::default(), now).unwrap();
        assert_eq!(r.next(now).unwrap().buttons, 1);
        assert_eq!(r.next(now).unwrap().buttons, 0);
        r.submit(down.clone(), now).unwrap();
        r.route(1, false);
        r.route(1, true);
        r.next(now);
        r.submit(down.clone(), now).unwrap();
        let neutral = r.next(now).unwrap();
        assert_eq!(neutral.buttons, 0);
        assert_eq!(neutral.triggers, [0, 0]);
        assert_eq!(neutral.sticks, [0; 4]);
        down.buttons = 2;
        down.triggers = [0; 2];
        down.sticks = [0; 4];
        r.submit(down, now).unwrap();
        assert_eq!(r.next(now).unwrap().buttons, 2);
        r.submit(InputState::default(), now).unwrap();
        r.next(now);
        let mut c = Config::default();
        c.mapping[1] = 0;
        r.configure(c).unwrap();
        r.next(now);
        r.submit(
            InputState {
                buttons: 3,
                ..Default::default()
            },
            now,
        )
        .unwrap();
        r.submit(
            InputState {
                buttons: 2,
                ..Default::default()
            },
            now,
        )
        .unwrap();
        assert_eq!(r.next(now).unwrap().buttons, 1);
        assert_eq!(r.next(now + Duration::from_millis(501)).unwrap().buttons, 0);
    }

    #[test]
    fn analog_trigger_combos_validate_and_capture_once() {
        let now = Instant::now();
        let mut config = Config::default();
        config.menu_combo = (1 << 16) | (1 << 17);
        let mut router = Router::default();
        router.configure(config.clone()).unwrap();
        router.route(1, true);
        router.next(now);
        let input = InputState {
            triggers: [65, 65],
            ..Default::default()
        };
        router.submit(input.clone(), now).unwrap();
        assert!(router.take_menu());
        assert_eq!(router.next(now).unwrap().triggers, [0, 0]);
        router.submit(input, now).unwrap();
        assert!(!router.take_menu());
        config.menu_combo |= 1 << 18;
        assert!(config.validate().is_err());
        config.menu_combo = 0;
        config.dpad_touch_combo = 1 << 31;
        assert!(config.validate().is_err());
    }
}
