use super::*;
use crate::hid::Sony;
use ::windows::Win32::UI::Input::XboxController::*;
use hidapi::{BusType, HidApi, HidDevice};
use std::collections::HashMap;
struct Pad {
    device: HidDevice,
    sony: Sony,
    path: String,
}
pub struct Driver {
    api: HidApi,
    pads: HashMap<String, Pad>,
    slots: [Option<String>; 4],
    sequence: u64,
    next_scan: Instant,
}
impl Driver {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            api: HidApi::new().map_err(|e| e.to_string())?,
            pads: HashMap::new(),
            slots: Default::default(),
            sequence: 0,
            next_scan: Instant::now(),
        })
    }
    pub fn poll(&mut self) -> Vec<Event> {
        let now = Instant::now();
        let mut events = Vec::new();
        if now >= self.next_scan {
            self.next_scan = now + Duration::from_secs(1);
            if let Err(e) = self.api.refresh_devices() {
                events.push(Event::Error(e.to_string()));
            } else {
                let found: Vec<_> = self
                    .api
                    .device_list()
                    .filter(|d| {
                        d.vendor_id() == 0x054c
                            && crate::hid::model(d.product_id()).is_some()
                            && d.usage_page() == 1
                            && matches!(d.usage(), 4 | 5)
                    })
                    .cloned()
                    .collect();
                let paths: Vec<_> = found
                    .iter()
                    .map(|d| d.path().to_string_lossy().into_owned())
                    .collect();
                let removed: Vec<_> = self
                    .pads
                    .iter()
                    .filter(|(_, p)| !paths.contains(&p.path))
                    .map(|(id, _)| id.clone())
                    .collect();
                for id in removed {
                    self.pads.remove(&id);
                    events.push(Event::Removed(id));
                }
                for d in found {
                    let path = d.path().to_string_lossy().into_owned();
                    if self.pads.values().any(|p| p.path == path) {
                        continue;
                    }
                    match d.open_device(&self.api) {
                        Ok(device) => {
                            self.sequence += 1;
                            let id = format!("hid-{}", self.sequence);
                            let model = crate::hid::model(d.product_id()).unwrap();
                            let transport = if matches!(d.bus_type(), BusType::Bluetooth) {
                                Transport::Bluetooth
                            } else {
                                Transport::Usb
                            };
                            let mut sony = Sony::new(model, transport);
                            sony.details.product = d.product_id();
                            let mut report = [0; 64];
                            report[0] = sony.calibration_report();
                            if let Ok(n) = device.get_feature_report(&mut report) {
                                sony.calibrate(&report[..n]);
                            }
                            if model == Model::DualSense {
                                report.fill(0);
                                report[0] = 0x20;
                                if let Ok(n) = device.get_feature_report(&mut report) {
                                    sony.firmware_report(&report[..n]);
                                }
                            }
                            let _ = device.set_blocking_mode(false);
                            events.push(Event::Added(Device {
                                id: id.clone(),
                                name: d
                                    .product_string()
                                    .unwrap_or("PlayStation Controller")
                                    .into(),
                                transport: if transport == Transport::Bluetooth {
                                    "bluetooth"
                                } else {
                                    "usb"
                                }
                                .into(),
                                rumble: true,
                                triggers: model == Model::DualSense,
                                touch: true,
                                motion: true,
                                battery: None,
                                calibrated: sony.calibrated,
                                details: sony.details.clone(),
                            }));
                            self.pads.insert(id, Pad { device, sony, path });
                        }
                        Err(e) => events.push(Event::Error(e.to_string())),
                    }
                }
            }
        }
        let mut removed = Vec::new();
        for (id, pad) in &mut self.pads {
            let mut data = [0; 256];
            for _ in 0..32 {
                match pad.device.read_timeout(&mut data, 0) {
                    Ok(0) => break,
                    Ok(n) => {
                        if let Some(packet) = crate::dualsense::microphone_packet(&data[..n]) {
                            events.push(Event::Microphone(id.clone(), packet));
                            continue;
                        }
                        let old = pad.sony.transport;
                        if let Some(state) = pad.sony.parse(&data[..n], now) {
                            events.push(Event::Details(id.clone(), pad.sony.details.clone()));
                            if pad.sony.take_microphone_toggle() {
                                events.push(Event::MicrophoneToggle(id.clone()));
                            }
                            if pad.sony.needs_led_refresh() {
                                events.push(Event::FeedbackReady(id.clone()));
                            }
                            if old != pad.sony.transport {
                                let mut report = [0; 64];
                                report[0] = pad.sony.calibration_report();
                                if let Ok(n) = pad.device.get_feature_report(&mut report) {
                                    pad.sony.calibrate(&report[..n]);
                                }
                            }
                            events.push(Event::Sample(
                                id.clone(),
                                state,
                                pad.sony.battery,
                                pad.sony.calibrated,
                                Some(
                                    if pad.sony.transport == Transport::Bluetooth {
                                        "bluetooth"
                                    } else {
                                        "usb"
                                    }
                                    .into(),
                                ),
                            ));
                        }
                    }
                    Err(_) => {
                        removed.push(id.clone());
                        break;
                    }
                }
            }
        }
        for id in removed {
            self.pads.remove(&id);
            events.push(Event::Removed(id));
        }
        for slot in 0..4 {
            let mut state = XINPUT_STATE::default();
            let result = unsafe { XInputGetState(slot as u32, &mut state) };
            if result != 0 {
                if let Some(id) = self.slots[slot].take() {
                    events.push(Event::Removed(id));
                }
                continue;
            }
            if self.slots[slot].is_none() {
                self.sequence += 1;
                let id = format!("xinput-{slot}-{}", self.sequence);
                events.push(Event::Added(Device {
                    id: id.clone(),
                    name: format!("Xbox Controller {}", slot + 1),
                    transport: "xinput".into(),
                    rumble: true,
                    triggers: false,
                    touch: false,
                    motion: false,
                    battery: None,
                    calibrated: true,
                    details: Default::default(),
                }));
                self.slots[slot] = Some(id);
            }
            let g = state.Gamepad;
            let mut input = InputState::default();
            let b = g.wButtons.0;
            for (mask, bit) in [
                (0x1000, 0),
                (0x2000, 1),
                (0x4000, 2),
                (0x8000, 3),
                (4, 4),
                (8, 5),
                (1, 6),
                (2, 7),
                (0x100, 8),
                (0x200, 9),
                (0x40, 10),
                (0x80, 11),
                (0x10, 12),
                (0x20, 13),
            ] {
                if b & mask != 0 {
                    input.buttons |= 1 << bit;
                }
            }
            input.triggers = [g.bLeftTrigger, g.bRightTrigger];
            input.sticks = [
                g.sThumbLX,
                g.sThumbLY.saturating_neg(),
                g.sThumbRX,
                g.sThumbRY.saturating_neg(),
            ];
            let mut battery = XINPUT_BATTERY_INFORMATION::default();
            let level = if unsafe {
                XInputGetBatteryInformation(slot as u32, BATTERY_DEVTYPE_GAMEPAD, &mut battery)
            } == 0
                && matches!(
                    battery.BatteryType,
                    BATTERY_TYPE_ALKALINE | BATTERY_TYPE_NIMH
                ) {
                Some(battery.BatteryLevel.0 as f32 / 3.)
            } else {
                None
            };
            events.push(Event::Sample(
                self.slots[slot].clone().unwrap(),
                input,
                level,
                true,
                None,
            ));
        }
        events
    }
    pub fn capture(&mut self, _: bool) {}
    pub fn reset_motion(&mut self, id: &str) {
        if let Some(p) = self.pads.get_mut(id) {
            p.sony.reset_motion();
        }
    }
    pub fn raw_output(&mut self, id: &str, report: Vec<u8>) -> Result<(), String> {
        let pad = self.pads.get_mut(id).ok_or("controller_disconnected")?;
        let report = pad.sony.media_report(report);
        let n = pad.device.write(&report).map_err(|e| e.to_string())?;
        if crate::hid::windows_output_completed(n, report.len()) {
            Ok(())
        } else {
            Err("controller_short_write".into())
        }
    }
    pub fn output(&mut self, id: &str, e: &Effects) -> Result<(), String> {
        if let Some(slot) = self.slots.iter().position(|s| s.as_deref() == Some(id)) {
            let vibration = XINPUT_VIBRATION {
                wLeftMotorSpeed: e.rumble[0] as u16 * 257,
                wRightMotorSpeed: e.rumble[1] as u16 * 257,
            };
            if unsafe { XInputSetState(slot as u32, &vibration) } != 0 {
                return Err("xinput_output".into());
            }
            return Ok(());
        }
        let pad = self.pads.get_mut(id).ok_or("controller_disconnected")?;
        for data in pad.sony.output_reports(e) {
            let size = pad.device.write(&data).map_err(|e| e.to_string())?;
            if !crate::hid::windows_output_completed(size, data.len()) {
                return Err("controller_output_short_write".into());
            }
        }
        pad.sony.output_completed();
        Ok(())
    }
}
