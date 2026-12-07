use super::*;
use crate::hid::Sony;
use std::{collections::HashMap, ffi::c_void};
#[repr(C)]
struct Raw {
    id: u64,
    kind: u32,
    product: u16,
    bluetooth: u8,
    capabilities: u8,
    length: u32,
    data: [u8; 256],
}
extern "C" {
    fn psrc_controllers_open() -> *mut c_void;
    fn psrc_controllers_poll(context: *mut c_void, events: *mut Raw, capacity: u32) -> i32;
    fn psrc_controllers_feature(context: *mut c_void, id: u64, data: *mut u8, capacity: u32)
        -> i32;
    fn psrc_controllers_output(context: *mut c_void, id: u64, data: *const u8, length: u32) -> i32;
    fn psrc_controllers_capture(context: *mut c_void, active: bool);
    fn psrc_controllers_close(context: *mut c_void);
}
pub struct Driver {
    context: *mut c_void,
    sony: HashMap<u64, Sony>,
    captured: bool,
}
impl Driver {
    pub fn new() -> Result<Self, String> {
        let context = unsafe { psrc_controllers_open() };
        if context.is_null() {
            return Err("apple_controller_init".into());
        }
        Ok(Self {
            context,
            sony: HashMap::new(),
            captured: false,
        })
    }
    pub fn poll(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        let mut raw: [Raw; 64] = unsafe { std::mem::zeroed() };
        let count = unsafe { psrc_controllers_poll(self.context, raw.as_mut_ptr(), 64) };
        for r in raw.iter().take(count.max(0) as usize) {
            let id = format!("apple-{}", r.id);
            let data = &r.data[..(r.length as usize).min(256)];
            match r.kind {
                1 => {
                    let model = crate::hid::model(r.product);
                    let transport = if r.bluetooth != 0 {
                        Transport::Bluetooth
                    } else {
                        Transport::Usb
                    };
                    if let Some(model) = model {
                        let mut sony = Sony::new(model, transport);
                        sony.details.product = r.product;
                        let mut calibration = [0u8; 64];
                        calibration[0] = sony.calibration_report();
                        let n = unsafe {
                            psrc_controllers_feature(
                                self.context,
                                r.id,
                                calibration.as_mut_ptr(),
                                64,
                            )
                        };
                        if n > 0 {
                            sony.calibrate(&calibration[..n as usize]);
                        }
                        if model == Model::DualSense {
                            let mut firmware = [0u8; 64];
                            firmware[0] = 0x20;
                            let n = unsafe {
                                psrc_controllers_feature(
                                    self.context,
                                    r.id,
                                    firmware.as_mut_ptr(),
                                    64,
                                )
                            };
                            if n > 0 {
                                sony.firmware_report(&firmware[..n as usize]);
                            }
                        }
                        self.sony.insert(r.id, sony);
                    }
                    events.push(Event::Added(Device {
                        id,
                        name: String::from_utf8_lossy(data).into(),
                        transport: if model.is_some() {
                            if r.bluetooth != 0 {
                                "bluetooth"
                            } else {
                                "usb"
                            }
                        } else {
                            "system"
                        }
                        .into(),
                        rumble: r.capabilities & 1 != 0,
                        triggers: model == Some(Model::DualSense),
                        touch: model.is_some(),
                        motion: r.capabilities & 8 != 0,
                        battery: None,
                        calibrated: false,
                        details: self
                            .sony
                            .get(&r.id)
                            .map(|s| s.details.clone())
                            .unwrap_or_default(),
                    }));
                }
                2 => {
                    self.sony.remove(&r.id);
                    events.push(Event::Removed(id));
                }
                3 => {
                    if let Some(sony) = self.sony.get_mut(&r.id) {
                        if let Some(packet) = crate::dualsense::microphone_packet(data) {
                            events.push(Event::Microphone(id.clone(), packet));
                            continue;
                        }
                        if let Some(input) = sony.parse(data, Instant::now()) {
                            events.push(Event::Details(id.clone(), sony.details.clone()));
                            if sony.take_microphone_toggle() {
                                events.push(Event::MicrophoneToggle(id.clone()));
                            }
                            if sony.needs_led_refresh() {
                                events.push(Event::FeedbackReady(id.clone()));
                            }
                            events.push(Event::Sample(
                                id,
                                input,
                                sony.battery,
                                sony.calibrated,
                                Some(
                                    if sony.transport == Transport::Usb {
                                        "usb"
                                    } else {
                                        "bluetooth"
                                    }
                                    .into(),
                                ),
                            ));
                        }
                    }
                }
                4 => {
                    if data.len() < 52 {
                        continue;
                    }
                    let mut s = InputState::default();
                    s.buttons = u16::from_ne_bytes([data[0], data[1]]);
                    s.triggers = [data[2], data[3]];
                    for i in 0..4 {
                        s.sticks[i] =
                            i16::from_ne_bytes(data[4 + i * 2..6 + i * 2].try_into().unwrap());
                    }
                    for i in 0..3 {
                        s.gyro[i] =
                            f32::from_ne_bytes(data[12 + i * 4..16 + i * 4].try_into().unwrap());
                        s.accel[i] =
                            f32::from_ne_bytes(data[24 + i * 4..28 + i * 4].try_into().unwrap());
                    }
                    for i in 0..4 {
                        s.orientation[i] =
                            f32::from_ne_bytes(data[36 + i * 4..40 + i * 4].try_into().unwrap());
                    }
                    if s.validate().is_ok() {
                        events.push(Event::Sample(
                            id,
                            s,
                            if data.len() >= 56 {
                                let level = f32::from_ne_bytes(data[52..56].try_into().unwrap());
                                (level >= 0.).then_some(level.min(1.))
                            } else {
                                None
                            },
                            true,
                            None,
                        ));
                    }
                }
                5 => events.push(Event::Error("apple_controller_open".into())),
                6 => {
                    self.sony.clear();
                    events.push(Event::Reset);
                }
                _ => {}
            }
        }
        events
    }
    pub fn capture(&mut self, active: bool) {
        if self.captured != active {
            self.captured = active;
            unsafe { psrc_controllers_capture(self.context, active) }
        }
    }
    pub fn reset_motion(&mut self, id: &str) {
        if let Some(sony) = id
            .strip_prefix("apple-")
            .and_then(|v| v.parse::<u64>().ok())
            .and_then(|v| self.sony.get_mut(&v))
        {
            sony.reset_motion();
        }
    }
    pub fn raw_output(&mut self, id: &str, report: Vec<u8>) -> Result<(), String> {
        let id = id
            .strip_prefix("apple-")
            .and_then(|v| v.parse::<u64>().ok())
            .ok_or("controller_id")?;
        let sony = self.sony.get_mut(&id).ok_or("controller_disconnected")?;
        let report = sony.media_report(report);
        if unsafe {
            psrc_controllers_output(self.context, id, report.as_ptr(), report.len() as u32)
        } < 0
        {
            return Err("controller_media_output".into());
        }
        Ok(())
    }
    pub fn output(&mut self, id: &str, e: &Effects) -> Result<(), String> {
        let id = id
            .strip_prefix("apple-")
            .and_then(|v| v.parse::<u64>().ok())
            .ok_or("controller_id")?;
        let reports = if let Some(sony) = self.sony.get_mut(&id) {
            sony.output_reports(e)
        } else {
            vec![e.rumble.to_vec()]
        };
        for report in reports {
            let result = unsafe {
                psrc_controllers_output(self.context, id, report.as_ptr(), report.len() as u32)
            };
            if result < 0 {
                return Err("controller_output".into());
            }
        }
        if let Some(sony) = self.sony.get_mut(&id) {
            sony.output_completed();
        }
        Ok(())
    }
}
impl Drop for Driver {
    fn drop(&mut self) {
        unsafe { psrc_controllers_close(self.context) }
    }
}
