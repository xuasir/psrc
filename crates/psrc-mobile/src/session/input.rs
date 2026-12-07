//! 移动触屏输入只负责平台快照交接，编码与发送沿共享 Takion 调度。
use super::{lookup, Session};
use psengine_takion::input::{InputState, Touch};
use std::{
    collections::VecDeque,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct PSRCVirtualTouch {
    pub active: u8,
    pub id: u8,
    pub x: u16,
    pub y: u16,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct PSRCVirtualInput {
    pub buttons: u16,
    pub l2: u8,
    pub r2: u8,
    pub left_x: i16,
    pub left_y: i16,
    pub right_x: i16,
    pub right_y: i16,
    pub touch1: PSRCVirtualTouch,
    pub touch2: PSRCVirtualTouch,
}
impl PSRCVirtualInput {
    fn state(self) -> Option<InputState> {
        if self.touch1.active > 1 || self.touch2.active > 1 {
            return None;
        }
        let touch = |t: PSRCVirtualTouch| {
            (t.active == 1).then_some(Touch {
                id: t.id,
                x: t.x,
                y: t.y,
            })
        };
        let state = InputState {
            buttons: self.buttons,
            triggers: [self.l2, self.r2],
            sticks: [self.left_x, self.left_y, self.right_x, self.right_y],
            touches: [touch(self.touch1), touch(self.touch2)],
            ..InputState::default()
        };
        state.validate().ok()?;
        Some(state)
    }
}

#[derive(Default)]
pub(super) struct InputQueue {
    pending: VecDeque<InputState>,
    last_received: Option<Instant>,
    expired: bool,
    native: app_input::Router,
    native_mode: bool,
    physical: InputState,
    virtual_state: InputState,
    device_generation: u64,
    timestamps: [u64; 2],
}
impl InputQueue {
    fn push(&mut self, state: InputState, now: Instant) -> bool {
        self.last_received = Some(now);
        self.expired = false;
        // 相同数字状态保留最新轴位置，短按和触点身份变化保持顺序。
        if let Some(last) = self.pending.back_mut() {
            if last.buttons == state.buttons
                && last.triggers == state.triggers
                && last.touches.map(|t| t.map(|t| t.id)) == state.touches.map(|t| t.map(|t| t.id))
            {
                *last = state;
                return true;
            }
        }
        if self.pending.len() >= 64 {
            self.pending.clear();
            self.pending.push_back(InputState::default());
            return false;
        }
        self.pending.push_back(state);
        true
    }
    pub(super) fn next(&mut self, now: Instant) -> Option<InputState> {
        if self.native_mode {
            return self.native.next(now);
        }
        if !self.expired
            && self
                .last_received
                .is_some_and(|t| now.saturating_duration_since(t) >= Duration::from_millis(500))
        {
            self.pending.clear();
            self.pending.push_back(InputState::default());
            self.expired = true;
        }
        self.pending.pop_front()
    }
    pub(super) fn retry(&mut self, state: InputState) {
        if self.native_mode {
            self.native.retry(state);
            return;
        }
        self.pending.push_front(state);
    }
}
pub(super) fn reset(session: &Session) {
    let mut queue = session.input.lock().unwrap_or_else(|e| e.into_inner());
    session.input_ready.store(false, Ordering::Release);
    queue.pending.clear();
    queue.last_received = None;
    queue
        .native
        .route(session.generation.load(Ordering::Acquire), false);
    queue.native.release();
}

/// 返回 1 表示接收，0 表示等待就绪/背压，-1 表示代次或输入无效。
/// # Safety
/// input 指向一个有效的 PSRCVirtualInput；函数只同步复制小型控制快照。
#[no_mangle]
pub unsafe extern "C" fn psrc_mobile_virtual_input(
    id: u64,
    generation: u64,
    input: *const PSRCVirtualInput,
) -> i32 {
    if input.is_null() {
        return -1;
    }
    let Some(state) = input.read().state() else {
        return -1;
    };
    let Ok(session) = lookup(id) else {
        return -1;
    };
    let mut queue = session.input.lock().unwrap_or_else(|e| e.into_inner());
    if session.generation.load(Ordering::Acquire) != generation
        || session.stopping.load(Ordering::Acquire)
    {
        return -1;
    }
    if !session.input_ready.load(Ordering::Acquire) {
        return 0;
    }
    i32::from(queue.push(state, Instant::now()))
}

/// 版本 1：平台采集原始值，实体与触屏合流后统一映射。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PSRCControllerInput {
    pub size: u32,
    pub version: u16,
    pub source: u8,
    pub enabled: u8,
    pub device_generation: u64,
    pub timestamp_ns: u64,
    pub controls: PSRCVirtualInput,
    pub gyro_x: f32,
    pub gyro_y: f32,
    pub gyro_z: f32,
    pub accel_x: f32,
    pub accel_y: f32,
    pub accel_z: f32,
    pub orientation_x: f32,
    pub orientation_y: f32,
    pub orientation_z: f32,
    pub orientation_w: f32,
}
impl InputQueue {
    fn merged(&self) -> InputState {
        let mut out = self.physical.clone();
        out.buttons |= self.virtual_state.buttons;
        for i in 0..2 {
            out.triggers[i] = out.triggers[i].max(self.virtual_state.triggers[i]);
            if self.virtual_state.sticks[i * 2..i * 2 + 2]
                .iter()
                .any(|v| *v != 0)
            {
                out.sticks[i * 2..i * 2 + 2]
                    .copy_from_slice(&self.virtual_state.sticks[i * 2..i * 2 + 2]);
            }
        }
        if self.virtual_state.touches.iter().any(Option::is_some) {
            out.touches = self.virtual_state.touches;
        }
        out
    }
    fn submit_native(&mut self, generation: u64, input: PSRCControllerInput, ready: bool) -> i32 {
        if input.size as usize != std::mem::size_of::<PSRCControllerInput>()
            || input.version != 1
            || input.source > 1
            || input.enabled > 1
        {
            return -1;
        }
        let Some(mut state) = input.controls.state() else {
            return -1;
        };
        state.gyro = [input.gyro_x, input.gyro_y, input.gyro_z];
        state.accel = [input.accel_x, input.accel_y, input.accel_z];
        state.orientation = [
            input.orientation_x,
            input.orientation_y,
            input.orientation_z,
            input.orientation_w,
        ];
        if state.validate().is_err() {
            return -1;
        }
        let source = input.source as usize;
        if source == 1 {
            if input.device_generation < self.device_generation {
                return -1;
            }
            if input.device_generation != self.device_generation {
                self.device_generation = input.device_generation;
                self.timestamps[1] = 0;
                self.physical = state.clone();
                self.native.handoff(self.merged());
            }
        }
        if input.timestamp_ns <= self.timestamps[source] {
            return -1;
        }
        self.timestamps[source] = input.timestamp_ns;
        self.native_mode = true;
        if source == 0 {
            self.virtual_state = state;
        } else {
            self.physical = state;
        }
        self.native.route(generation, ready && input.enabled == 1);
        if self.native.submit(self.merged(), Instant::now()).is_err() {
            return 0;
        }
        if self.native.take_menu() {
            self.native.route(generation, false);
            return 2;
        }
        1
    }
}
/// 1 接收、2 打开串流菜单、0 背压、-1 无效/迟到。
/// # Safety
/// input 指向一个有效的 PSRCControllerInput，调用期间保持可读。
#[no_mangle]
pub unsafe extern "C" fn psrc_mobile_controller_input(
    id: u64,
    generation: u64,
    input: *const PSRCControllerInput,
) -> i32 {
    if input.is_null() {
        return -1;
    }
    let Ok(session) = lookup(id) else {
        return -1;
    };
    let mut queue = session.input.lock().unwrap_or_else(|e| e.into_inner());
    if session.generation.load(Ordering::Acquire) != generation
        || session.stopping.load(Ordering::Acquire)
    {
        return -1;
    }
    queue.submit_native(
        generation,
        input.read(),
        session.input_ready.load(Ordering::Acquire),
    )
}
/// # Safety
/// config 指向有效的 NUL 结尾 JSON，长度最多 4096 字节。
#[no_mangle]
pub unsafe extern "C" fn psrc_mobile_controller_config(
    id: u64,
    generation: u64,
    config: *const std::ffi::c_char,
) -> i32 {
    if config.is_null() {
        return -1;
    }
    let bytes = std::ffi::CStr::from_ptr(config).to_bytes();
    if bytes.len() > 4096 {
        return -1;
    }
    let Ok(config) = serde_json::from_slice::<app_input::Config>(bytes) else {
        return -1;
    };
    let Ok(session) = lookup(id) else {
        return -1;
    };
    let mut queue = session.input.lock().unwrap_or_else(|e| e.into_inner());
    if session.generation.load(Ordering::Acquire) != generation
        || session.stopping.load(Ordering::Acquire)
    {
        return -1;
    }
    i32::from(queue.native.configure(config).is_ok())
}

/// 主机运动复位只重置姿态参考，按键和轴状态保持连续。
#[no_mangle]
pub extern "C" fn psrc_mobile_controller_motion_reset(id: u64, generation: u64) -> i32 {
    let Ok(session) = lookup(id) else {
        return -1;
    };
    let mut queue = session.input.lock().unwrap_or_else(|e| e.into_inner());
    if session.generation.load(Ordering::Acquire) != generation
        || session.stopping.load(Ordering::Acquire)
    {
        return -1;
    }
    queue.native.reset_motion();
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_abi_merges_analog_edges_rejects_late_devices_and_gates_menu() {
        assert_eq!(std::mem::size_of::<PSRCControllerInput>(), 88);
        let mut queue = InputQueue::default();
        let now = Instant::now();
        let mut input = PSRCControllerInput {
            size: 88,
            version: 1,
            source: 1,
            enabled: 1,
            device_generation: 2,
            timestamp_ns: 1,
            controls: PSRCVirtualInput::default(),
            gyro_x: 0.,
            gyro_y: 0.,
            gyro_z: 0.,
            accel_x: 0.,
            accel_y: 1.,
            accel_z: 0.,
            orientation_x: 0.,
            orientation_y: 0.,
            orientation_z: 0.,
            orientation_w: 1.,
        };
        assert_eq!(queue.submit_native(1, input, true), 1);
        queue.next(now);
        input.timestamp_ns = 2;
        input.controls.l2 = 64;
        input.controls.buttons = 1;
        assert_eq!(queue.submit_native(1, input, true), 1);
        input.timestamp_ns = 3;
        input.controls.buttons = 0;
        assert_eq!(queue.submit_native(1, input, true), 1);
        let down = queue.next(now).unwrap();
        assert_eq!(down.buttons, 1);
        assert_eq!(down.triggers, [64, 0]);
        assert_eq!(queue.next(now).unwrap().buttons, 0);
        input.source = 0;
        input.timestamp_ns = 4;
        input.controls.buttons = 2;
        input.controls.l2 = 0;
        input.controls.r2 = 128;
        assert_eq!(queue.submit_native(1, input, true), 1);
        let merged = queue.next(now).unwrap();
        assert_eq!(merged.triggers, [64, 128]);
        input.enabled = 0;
        input.timestamp_ns = 5;
        assert_eq!(queue.submit_native(1, input, true), 1);
        assert_eq!(queue.next(now).unwrap(), InputState::default());
        input.source = 1;
        input.device_generation = 1;
        input.timestamp_ns = 6;
        assert_eq!(queue.submit_native(1, input, true), -1);
        input.device_generation = 2;
        input.enabled = 1;
        input.controls = PSRCVirtualInput::default();
        assert_eq!(queue.submit_native(1, input, true), 1);
        queue.next(now);
        input.timestamp_ns = 7;
        input.controls.buttons = queue.native.config.menu_combo as u16;
        assert_eq!(queue.submit_native(1, input, true), 2);
        assert_eq!(queue.next(now).unwrap(), InputState::default());
        assert_eq!(queue.submit_native(1, input, true), -1);
    }
    #[test]
    fn preserves_edges_coalesces_axes_and_expires_to_neutral() {
        let mut queue = InputQueue::default();
        let now = Instant::now();
        let mut held = InputState {
            buttons: 1,
            triggers: [255, 0],
            ..InputState::default()
        };
        assert!(queue.push(held.clone(), now));
        held.sticks[0] = 1200;
        assert!(queue.push(held.clone(), now));
        assert!(queue.push(InputState::default(), now));
        assert_eq!(queue.next(now), Some(held.clone()));
        assert_eq!(queue.next(now), Some(InputState::default()));
        assert!(queue.push(held, now));
        assert_eq!(
            queue.next(now + Duration::from_millis(501)),
            Some(InputState::default())
        );
        assert_eq!(queue.next(now + Duration::from_millis(502)), None);
        for i in 0..64 {
            assert!(queue.push(
                InputState {
                    buttons: (i % 2) as u16,
                    ..InputState::default()
                },
                now
            ));
        }
        assert!(!queue.push(
            InputState {
                buttons: 2,
                ..InputState::default()
            },
            now
        ));
        assert_eq!(queue.next(now), Some(InputState::default()));
    }
    #[test]
    fn validates_touch_slots_and_wire_ranges() {
        let mut input = PSRCVirtualInput::default();
        input.touch1 = PSRCVirtualTouch {
            active: 1,
            id: 1,
            x: 1920,
            y: 942,
        };
        assert!(input.state().is_some());
        input.touch2 = input.touch1;
        assert!(input.state().is_none());
        input.touch2.id = 2;
        assert!(input.state().is_some());
        input.touch2.y = 943;
        assert!(input.state().is_none());
    }
}
