//! HID 报告事实及校准，依据 docs/protocol/controller-hid.md。
use crate::{InputState, Touch};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    DualSense,
    DualShock,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    Usb,
    Bluetooth,
}
#[derive(Clone, Debug)]
pub struct Effects {
    pub rumble: [u8; 2],
    pub triggers: [[u8; 11]; 2],
    pub led: [u8; 3],
    pub player: u8,
    pub audio_haptics: bool,
    pub intensity: u8,
    pub microphone_muted: bool,
    pub speaker: bool,
    pub headset: bool,
    pub speaker_preamp: u8,
    pub microphone_source: crate::dualsense::MicrophoneSource,
}
impl Default for Effects {
    fn default() -> Self {
        let mut triggers = [[0; 11]; 2];
        triggers[0][0] = 5;
        triggers[1][0] = 5;
        Self {
            rumble: [0; 2],
            triggers,
            led: [0, 67, 156],
            player: 0,
            audio_haptics: false,
            intensity: 0,
            microphone_muted: true,
            speaker: false,
            headset: false,
            speaker_preamp: 2,
            microphone_source: crate::dualsense::MicrophoneSource::BuiltIn,
        }
    }
}
pub fn model(product: u16) -> Option<Model> {
    match product {
        0x0ce6 | 0x0df2 => Some(Model::DualSense),
        0x05c4 | 0x09cc | 0x0ba0 => Some(Model::DualShock),
        _ => None,
    }
}
pub fn crc(prefix: u8, bytes: &[u8]) -> u32 {
    let mut c = !0u32;
    for b in std::iter::once(&prefix).chain(bytes.iter()) {
        c ^= *b as u32;
        for _ in 0..8 {
            c = (c >> 1) ^ if c & 1 != 0 { 0xedb88320 } else { 0 };
        }
    }
    !c
}
fn word(data: &[u8], offset: usize) -> f32 {
    i16::from_le_bytes([data[offset], data[offset + 1]]) as f32
}
#[derive(Clone)]
pub struct Sony {
    pub model: Model,
    pub transport: Transport,
    pub battery: Option<f32>,
    pub calibrated: bool,
    pub details: crate::dualsense::Details,
    calibration: [[f32; 2]; 6],
    orientation: [f32; 4],
    last_time: Option<std::time::Instant>,
    last_sensor: Option<u32>,
    firmware: u16,
    sequence: u8,
    led_ready: bool,
    led_reset_done: bool,
    microphone_held: bool,
    microphone_toggle: bool,
}
impl Sony {
    pub fn new(model: Model, transport: Transport) -> Self {
        let gyro = std::f32::consts::PI / (180. * 16.);
        Self {
            model,
            transport,
            battery: None,
            calibrated: false,
            details: Default::default(),
            calibration: [
                [0., gyro],
                [0., gyro],
                [0., gyro],
                [0., 1. / 8192.],
                [0., 1. / 8192.],
                [0., 1. / 8192.],
            ],
            orientation: [0., 0., 0., 1.],
            last_time: None,
            last_sensor: None,
            firmware: 0,
            sequence: 0,
            led_ready: false,
            led_reset_done: false,
            microphone_held: false,
            microphone_toggle: false,
        }
    }
    pub fn firmware_report(&mut self, data: &[u8]) {
        if self.model == Model::DualSense && data.len() >= 46 && data[0] == 0x20 {
            self.firmware = u16::from_le_bytes([data[44], data[45]]);
            self.details.firmware = self.firmware;
        }
    }
    pub fn calibration_report(&self) -> u8 {
        if self.model == Model::DualSense || self.transport == Transport::Bluetooth {
            5
        } else {
            2
        }
    }
    pub fn calibrate(&mut self, data: &[u8]) -> bool {
        if data.len() < 35 {
            return false;
        }
        if self.transport == Transport::Bluetooth
            && (data.len() < 41
                || crc(0xa3, &data[..37]) != u32::from_le_bytes(data[37..41].try_into().unwrap()))
        {
            return false;
        }
        let paired = self.model == Model::DualSense || self.transport == Transport::Bluetooth;
        let speed = word(data, 19) + word(data, 21);
        let mut cal = self.calibration;
        for i in 0..3 {
            let bias = word(data, 1 + i * 2);
            let plus = word(data, 7 + if paired { i * 4 } else { i * 2 });
            let minus = word(data, if paired { 9 + i * 4 } else { 13 + i * 2 });
            if (plus - minus).abs() < 1. || speed <= 0. {
                return false;
            }
            cal[i] = [bias, speed / (plus - minus) * std::f32::consts::PI / 180.];
            let p = word(data, 23 + i * 4);
            let m = word(data, 25 + i * 4);
            if (p - m).abs() < 1. {
                return false;
            }
            cal[i + 3] = [(p + m) * 0.5, 2. / (p - m)];
        }
        if cal.iter().any(|v| !v[1].is_finite() || v[1] <= 0.) {
            return false;
        }
        self.calibration = cal;
        self.calibrated = true;
        true
    }
    pub fn parse(&mut self, report: &[u8], now: std::time::Instant) -> Option<InputState> {
        let id = *report.first()?;
        if (self.model == Model::DualSense && id == 0x31)
            || (self.model == Model::DualShock && id == 0x11)
        {
            if report.len() != 78
                || crc(0xa1, &report[..74]) != u32::from_le_bytes(report[74..].try_into().ok()?)
            {
                return None;
            }
            self.transport = Transport::Bluetooth;
            if self.model == Model::DualSense && !matches!(report[1] & 15, 0 | 1) {
                return None;
            }
        }
        let (data, simple) = match (self.model, id) {
            (Model::DualSense, 0x31) => (report.get(2..)?, false),
            (Model::DualSense, 1) => (report.get(1..)?, report.len() < 64),
            (Model::DualShock, 0x11) => (report.get(3..)?, false),
            (Model::DualShock, 1) => (report.get(1..)?, false),
            _ => return None,
        };
        if data.len() < 9 {
            return None;
        }
        let mut state = InputState::default();
        if self.model == Model::DualSense && !simple {
            self.details.edge_buttons = if self.details.product == 0x0df2 {
                data.get(9).copied().unwrap_or(0) >> 4
            } else {
                0
            };
            self.details.headphones = data.get(53).is_some_and(|v| v & 1 != 0);
            self.details.headset_microphone = data.get(53).is_some_and(|v| v & 2 != 0);
            self.details.charging = data.get(52).is_some_and(|v| v >> 4 == 1);
        }
        for (out, v) in state.sticks.iter_mut().zip(data[..4].iter()) {
            *out = (*v as i32 * 257 - 32768) as i16;
        }
        let button_offset = if self.model == Model::DualSense && !simple {
            7
        } else {
            4
        };
        let b = data.get(button_offset..button_offset + 3)?;
        let hat = b[0] & 15;
        for (mask, bit) in [(0x20, 0), (0x40, 1), (0x10, 2), (0x80, 3)] {
            if b[0] & mask != 0 {
                state.buttons |= 1 << bit;
            }
        }
        for (mask, bit) in [(1, 8), (2, 9), (16, 13), (32, 12), (64, 10), (128, 11)] {
            if b[1] & mask != 0 {
                state.buttons |= 1 << bit;
            }
        }
        if b[2] & 1 != 0 {
            state.buttons |= 1 << 15;
        }
        if b[2] & 2 != 0 {
            state.buttons |= 1 << 14;
        }
        state.buttons |= match hat {
            0 => 1 << 6,
            1 => (1 << 6) | (1 << 5),
            2 => 1 << 5,
            3 => (1 << 5) | (1 << 7),
            4 => 1 << 7,
            5 => (1 << 7) | (1 << 4),
            6 => 1 << 4,
            7 => (1 << 4) | (1 << 6),
            _ => 0,
        };
        let trigger = if self.model == Model::DualSense && !simple {
            4
        } else {
            7
        };
        state
            .triggers
            .copy_from_slice(data.get(trigger..trigger + 2)?);
        if self.model == Model::DualSense {
            // 禁音键属于本地语音控制，独立于送往主机的 16 位游戏按键。
            let pressed = !simple && b[2] & 4 != 0;
            self.microphone_toggle = !simple && self.microphone_held && !pressed;
            self.microphone_held = pressed;
        }
        if simple {
            return Some(state);
        }
        let (gyro, accel, touch, battery) = if self.model == Model::DualSense {
            (15, 21, 32, 52)
        } else {
            (12, 18, 34, 29)
        };
        if data.len() > battery {
            self.battery = Some(((data[battery] & 15) as f32 * 0.1 + 0.05).min(1.));
        }
        if data.len() >= touch + 8 {
            for i in 0..2 {
                let p = &data[touch + i * 4..touch + i * 4 + 4];
                if p[0] & 128 == 0 {
                    let x = p[1] as u16 | ((p[2] as u16 & 15) << 8);
                    let y = (p[2] as u16 >> 4) | ((p[3] as u16) << 4);
                    let height = if self.model == Model::DualSense {
                        1079u32
                    } else {
                        941
                    };
                    state.touches[i] = Some(Touch {
                        id: p[0] & 127,
                        x: x.min(1920),
                        y: (y as u32 * 942 / height).min(942) as u16,
                    });
                }
            }
        }
        if data.len() >= accel + 6 {
            for i in 0..3 {
                state.gyro[i] =
                    (word(data, gyro + i * 2) - self.calibration[i][0]) * self.calibration[i][1];
                state.accel[i] = (word(data, accel + i * 2) - self.calibration[i + 3][0])
                    * self.calibration[i + 3][1];
            }
            let sensor = if self.model == Model::DualSense {
                u32::from_le_bytes(data[27..31].try_into().ok()?)
            } else {
                u16::from_le_bytes(data[9..11].try_into().ok()?) as u32
            };
            if self.model == Model::DualSense
                && self.transport == Transport::Bluetooth
                && sensor >= 10_200_000
            {
                self.led_ready = true;
            }
            let dt = self
                .last_sensor
                .map(|old| {
                    let delta = if self.model == Model::DualSense {
                        sensor.wrapping_sub(old)
                    } else {
                        (sensor as u16).wrapping_sub(old as u16) as u32
                    };
                    (delta as f32
                        * if self.model == Model::DualSense {
                            1. / 3_000_000.
                        } else {
                            16. / 3_000_000.
                        })
                    .min(0.05)
                })
                .unwrap_or(0.);
            self.last_sensor = Some(sensor);
            self.last_time = Some(now);
            let [x, y, z, w] = self.orientation;
            let [gx, gy, gz] = state.gyro;
            self.orientation = [
                x + (w * gx + y * gz - z * gy) * dt * 0.5,
                y + (w * gy + z * gx - x * gz) * dt * 0.5,
                z + (w * gz + x * gy - y * gx) * dt * 0.5,
                w - (x * gx + y * gy + z * gz) * dt * 0.5,
            ];
            let len = self.orientation.iter().map(|v| v * v).sum::<f32>().sqrt();
            if len > 0. {
                for v in &mut self.orientation {
                    *v /= len;
                }
            }
            state.orientation = self.orientation;
        }
        state.validate().ok()?;
        Some(state)
    }
    pub fn reset_motion(&mut self) {
        self.orientation = [0., 0., 0., 1.];
        self.last_time = None;
        self.last_sensor = None;
    }
    pub fn media_report(&mut self, mut report: Vec<u8>) -> Vec<u8> {
        if self.model == Model::DualSense
            && self.transport == Transport::Bluetooth
            && report.len() >= 6
        {
            report[1] = (self.sequence & 15) << 4;
            self.sequence = self.sequence.wrapping_add(1);
            let n = report.len() - 4;
            let checksum = crc(0xa2, &report[..n]);
            report[n..].copy_from_slice(&checksum.to_le_bytes());
        }
        report
    }
    pub fn take_microphone_toggle(&mut self) -> bool {
        std::mem::take(&mut self.microphone_toggle)
    }
    pub fn needs_led_refresh(&self) -> bool {
        self.model == Model::DualSense
            && self.transport == Transport::Bluetooth
            && self.led_ready
            && !self.led_reset_done
    }
    pub fn output_reports(&mut self, e: &Effects) -> Vec<Vec<u8>> {
        let mut reports = Vec::with_capacity(2);
        if self.needs_led_refresh() {
            // 蓝牙启动动画结束后，先独立复位灯光，再发送当前完整效果。
            let mut reset = self.output(e);
            reset[3..50].fill(0);
            reset[4] = 0x08;
            let checksum = crc(0xa2, &reset[..74]);
            reset[74..].copy_from_slice(&checksum.to_le_bytes());
            reports.push(reset);
        }
        reports.push(self.output(e));
        reports
    }
    pub fn output_completed(&mut self) {
        if self.needs_led_refresh() {
            self.led_reset_done = true;
        }
    }
    pub fn output(&mut self, e: &Effects) -> Vec<u8> {
        let bluetooth = self.transport == Transport::Bluetooth;
        let mut b = vec![
            0;
            if bluetooth {
                78
            } else if self.model == Model::DualSense {
                48
            } else {
                32
            }
        ];
        if self.model == Model::DualSense {
            let o = if bluetooth {
                b[0] = 0x31;
                b[1] = (self.sequence & 15) << 4;
                b[2] = 0x10;
                3
            } else {
                b[0] = 2;
                1
            };
            self.sequence = self.sequence.wrapping_add(1);
            b[o] = 0x0c
                | if e.audio_haptics {
                    0
                } else if self.firmware >= 0x0224 {
                    0x02
                } else {
                    0x03
                };
            if !e.audio_haptics && self.firmware >= 0x0224 {
                b[o + 38] = 0x04;
            }
            // 主机触觉/扳机强度字段有效。
            b[o + 1] = 0x03
                | 0x40
                | if !bluetooth || self.led_ready {
                    0x04 | 0x10
                } else {
                    0
                };
            if !e.audio_haptics {
                let scale = if self.firmware >= 0x0224 { 1 } else { 2 };
                b[o + 2] = e.rumble[1] / scale;
                b[o + 3] = e.rumble[0] / scale;
            }
            b[o + 8] = u8::from(e.microphone_muted);
            // 单独关闭麦克风电源，保留扬声器与触觉音频输出。
            b[o + 9] = if e.microphone_muted { 0x10 } else { 0 };
            {
                b[o] |= 0xe0; // 扬声器音量、麦克风音量、USB 音频路由有效。
                b[o + 5] = if e.speaker { 0x64 } else { 0 };
                if e.headset {
                    b[o] |= 0x10;
                    b[o + 4] = 0x7f;
                }
                b[o + 6] = 0x40;
                // 音频输出路径与麦克风源独立选择，静音由电源字段表达。
                b[o + 7] = if e.speaker { 0x30 } else { 0 } | e.microphone_source.bits();
                b[o + 1] |= 0x80;
                b[o + 37] = e.speaker_preamp.min(7);
            }
            b[o + 10..o + 21].copy_from_slice(&e.triggers[1]);
            b[o + 21..o + 32].copy_from_slice(&e.triggers[0]);
            b[o + 36] = e.intensity;
            b[o + 43] = match e.player % 5 {
                0 => 4,
                1 => 10,
                2 => 21,
                3 => 27,
                _ => 31,
            };
            b[o + 44..o + 47].copy_from_slice(&e.led);
        } else {
            let o = if bluetooth {
                b[0] = 0x11;
                b[1] = 0xc0;
                b[3] = 7;
                6
            } else {
                b[0] = 5;
                b[1] = 7;
                4
            };
            b[o] = e.rumble[1];
            b[o + 1] = e.rumble[0];
            b[o + 2..o + 5].copy_from_slice(&e.led);
        }
        if bluetooth {
            let crc = crc(0xa2, &b[..74]);
            b[74..].copy_from_slice(&crc.to_le_bytes());
        }
        b
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_hid_accepts_sync_and_padded_completion() {
        assert!(windows_output_completed(0, 48));
        assert!(windows_output_completed(48, 48));
        assert!(windows_output_completed(64, 48));
        assert!(windows_output_completed(78, 78));
        assert!(!windows_output_completed(47, 48));
    }
    #[test]
    fn microphone_release_and_usb_audio_controls_preserve_game_input() {
        let mut sony = Sony::new(Model::DualSense, Transport::Usb);
        let now = std::time::Instant::now();
        let mut report = [0; 64];
        report[0] = 1;
        report[1..5].fill(128);
        report[8] = 0x28;
        report[33] = 128;
        report[37] = 128;
        sony.parse(&report, now).unwrap();
        assert!(!sony.take_microphone_toggle());
        report[10] = 4;
        for _ in 0..3 {
            assert_eq!(sony.parse(&report, now).unwrap().buttons, 1);
            assert!(!sony.take_microphone_toggle());
        }
        report[10] = 0;
        sony.parse(&report, now).unwrap();
        assert!(sony.take_microphone_toggle());
        assert!(!sony.take_microphone_toggle());
        sony.parse(&report, now).unwrap();
        assert!(!sony.take_microphone_toggle());
        let mut effects = Effects::default();
        effects.speaker = true;
        let muted = sony.output(&effects);
        assert_eq!(muted[1] & 0xe0, 0xe0);
        assert_eq!(muted[2] & 3, 3);
        assert_eq!(muted[2] & 0x40, 0x40);
        assert_eq!(&muted[6..11], &[0x64, 0x40, 0x31, 1, 0x10]);
        effects.microphone_muted = false;
        effects.audio_haptics = true;
        let unmuted = sony.output(&effects);
        assert_eq!(&unmuted[9..11], &[0, 0]);
        assert_eq!(&unmuted[6..9], &[0x64, 0x40, 0x31]);
        effects.speaker = false;
        assert_eq!(sony.output(&effects)[8], 0x01);
        sony.transport = Transport::Bluetooth;
        let bt = sony.output(&effects);
        assert_eq!(bt[3] & 0xe0, 0xe0);
        assert_eq!(bt[4] & 3, 3);
        assert_eq!(bt[4] & 0x40, 0x40);
        assert_eq!(
            crc(0xa2, &bt[..74]),
            u32::from_le_bytes(bt[74..].try_into().unwrap())
        );
    }
    #[test]
    fn dualshock_reports_calibration_and_firmware_rumble() {
        let mut s = Sony::new(Model::DualShock, Transport::Usb);
        let mut usb = [0u8; 64];
        usb[0] = 1;
        usb[1..5].fill(128);
        usb[5] = 0x48;
        usb[35] = 128;
        usb[39] = 128;
        usb[8] = 64;
        let state = s.parse(&usb, std::time::Instant::now()).unwrap();
        assert_eq!(state.buttons, 2);
        assert_eq!(state.triggers[0], 64);
        let mut bt = [0u8; 78];
        bt[0] = 0x11;
        bt[3..66].copy_from_slice(&usb[1..]);
        let c = crc(0xa1, &bt[..74]);
        bt[74..].copy_from_slice(&c.to_le_bytes());
        assert!(s.parse(&bt, std::time::Instant::now()).is_some());
        let mut calibration = [0u8; 41];
        calibration[0] = 5;
        for i in 0..3 {
            calibration[7 + i * 4..9 + i * 4].copy_from_slice(&1000i16.to_le_bytes());
            calibration[9 + i * 4..11 + i * 4].copy_from_slice(&(-1000i16).to_le_bytes());
            calibration[23 + i * 4..25 + i * 4].copy_from_slice(&8192i16.to_le_bytes());
            calibration[25 + i * 4..27 + i * 4].copy_from_slice(&(-8192i16).to_le_bytes());
        }
        calibration[19..21].copy_from_slice(&1000i16.to_le_bytes());
        calibration[21..23].copy_from_slice(&1000i16.to_le_bytes());
        let c = crc(0xa3, &calibration[..37]);
        calibration[37..].copy_from_slice(&c.to_le_bytes());
        assert!(s.calibrate(&calibration));
        calibration[7] ^= 1;
        assert!(!s.calibrate(&calibration));
        let mut dual = Sony::new(Model::DualSense, Transport::Usb);
        let mut effects = Effects::default();
        effects.rumble = [100, 200];
        assert_eq!(dual.output(&effects)[3..5], [100, 50]);
        let mut firmware = [0u8; 64];
        firmware[0] = 0x20;
        firmware[44..46].copy_from_slice(&0x0224u16.to_le_bytes());
        dual.firmware_report(&firmware);
        let out = dual.output(&effects);
        assert_eq!(&out[3..5], &[200, 100]);
        assert_eq!(out[39] & 4, 4);
    }
    #[test]
    fn usb_bluetooth_touch_release_and_output_crc() {
        let mut s = Sony::new(Model::DualSense, Transport::Usb);
        let mut b = [0u8; 64];
        b[0] = 1;
        b[8] = 0x28;
        b[33] = 128;
        b[37] = 128;
        b[1..5].fill(128);
        assert_eq!(s.parse(&b, std::time::Instant::now()).unwrap().buttons, 1);
        b[33] = 3;
        b[34] = 0x80;
        b[35] = 3;
        let state = s.parse(&b, std::time::Instant::now()).unwrap();
        assert_eq!(state.touches[0].unwrap().id, 3);
        b[33] = 128;
        assert!(s.parse(&b, std::time::Instant::now()).unwrap().touches[0].is_none());
        s.transport = Transport::Bluetooth;
        let out = s.output(&Effects::default());
        assert_eq!(out.len(), 78);
        assert_eq!(
            crc(0xa2, &out[..74]),
            u32::from_le_bytes(out[74..].try_into().unwrap())
        );
        assert_eq!(out[4], 0xc3);
        let mut bt = vec![0; 78];
        bt[0] = 0x31;
        bt[2..65].copy_from_slice(&b[1..]);
        let c = crc(0xa1, &bt[..74]);
        bt[74..].copy_from_slice(&c.to_le_bytes());
        assert!(s.parse(&bt, std::time::Instant::now()).is_some());
        bt[10] ^= 1;
        assert!(s.parse(&bt, std::time::Instant::now()).is_none());
        bt[10] ^= 1;
        bt[29..33].copy_from_slice(&10_200_000u32.to_le_bytes());
        let c = crc(0xa1, &bt[..74]);
        bt[74..].copy_from_slice(&c.to_le_bytes());
        assert!(s.parse(&bt, std::time::Instant::now()).is_some());
        assert!(s.needs_led_refresh());
        let reports = s.output_reports(&Effects::default());
        assert_eq!(reports.len(), 2);
        assert_eq!(reports[0][3..5], [0, 8]);
        assert_eq!(reports[1][4], 0xd7);
        for report in &reports {
            assert_eq!(
                crc(0xa2, &report[..74]),
                u32::from_le_bytes(report[74..].try_into().unwrap())
            );
        }
        s.output_completed();
        s.reset_motion();
        assert!(!s.needs_led_refresh());
        assert_eq!(s.output_reports(&Effects::default()).len(), 1);
    }
}

// hidapi windows-native 同步 WriteFile 成功返回 0，异步成功返回补齐后的长度。
#[cfg(any(target_os = "windows", test))]
pub(crate) fn windows_output_completed(written: usize, report_length: usize) -> bool {
    written == 0 || written >= report_length
}
