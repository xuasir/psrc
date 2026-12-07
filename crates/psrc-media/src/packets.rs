//! 二进制媒体租约与有界队列；跨语言仅移动压缩数据和元数据。
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    ffi::{c_char, c_void, CString},
    sync::{Condvar, Mutex, OnceLock},
    time::{Duration, Instant},
};
use zeroize::Zeroize;

pub const STATUS: u32 = 1;
pub const VIDEO_CONFIG: u32 = 2;
pub const VIDEO: u32 = 3;
pub const AUDIO_CONFIG: u32 = 4;
pub const AUDIO: u32 = 5;
pub const CREDENTIAL: u32 = 6;
pub const EVENT: u32 = 7;
pub const AUTHORIZATION: u32 = 8;
pub const CONTROLLER: u32 = 9;
pub const HAPTICS: u32 = 10;
const PACKET_LIMIT: usize = 256;
const BYTE_LIMIT: usize = 16 * 1024 * 1024;

pub fn epoch() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}
pub fn nanos(time: Instant) -> u64 {
    time.saturating_duration_since(epoch())
        .as_nanos()
        .min(u64::MAX as u128) as u64
}
pub fn now_ns() -> u64 {
    nanos(Instant::now())
}

pub struct Packet {
    pub kind: u32,
    pub generation: u64,
    pub metadata: CString,
    pub data: Vec<u8>,
    pub frame: Option<u16>,
}
impl Packet {
    pub fn new(kind: u32, generation: u64, mut metadata: Value, data: Vec<u8>) -> Self {
        metadata["enqueuedNs"] = json!(now_ns());
        let frame = metadata["frame"].as_u64().map(|v| v as u16);
        Self {
            kind,
            generation,
            metadata: CString::new(metadata.to_string()).expect("JSON escaped NUL"),
            data,
            frame,
        }
    }
    fn size(&self) -> usize {
        self.metadata.as_bytes().len() + self.data.len()
    }
}
impl Drop for Packet {
    fn drop(&mut self) {
        self.data.zeroize();
        let metadata = std::mem::replace(&mut self.metadata, CString::default());
        metadata.into_bytes_with_nul().zeroize();
    }
}
#[derive(Default)]
struct QueueState {
    packets: VecDeque<Packet>,
    bytes: usize,
    closed: bool,
    dropped: u64,
    rejected_video: Option<(u64, u16)>,
}
#[derive(Default)]
pub struct PacketQueue {
    state: Mutex<QueueState>,
    ready: Condvar,
}
impl PacketQueue {
    /// 任何包挤掉视频都会封住视频出口，工作线程统一交回共享恢复管线。
    pub fn push(&self, packet: Packet) -> Result<(), String> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.closed {
            return Err("session_closed".into());
        }
        if packet.kind == VIDEO && state.rejected_video.is_some() {
            state.dropped += 1;
            return Ok(());
        }
        if packet.kind == HAPTICS {
            while state.packets.iter().filter(|p| p.kind == HAPTICS).count() >= 8 {
                let index = state.packets.iter().position(|p| p.kind == HAPTICS).unwrap();
                let old = state.packets.remove(index).unwrap(); state.bytes -= old.size(); state.dropped += 1;
            }
        }
        if packet.kind == STATUS {
            if let Some(index) = state.packets.iter().position(|p| p.kind == STATUS) {
                let old = state.packets.remove(index).unwrap();
                state.bytes -= old.size();
            }
        }
        let size = packet.size();
        if size > BYTE_LIMIT {
            if packet.kind == VIDEO {
                state.dropped += 1;
                Self::reject_video(&mut state, packet.generation, packet.frame);
                return Ok(());
            }
            return Err("media_packet_budget".into());
        }
        while state.packets.len() >= PACKET_LIMIT || state.bytes + size > BYTE_LIMIT {
            let Some(index) = state
                .packets
                .iter()
                .position(|p| matches!(p.kind, HAPTICS | CONTROLLER | VIDEO | AUDIO | STATUS | EVENT))
            else {
                return Err("media_metadata_budget".into());
            };
            let old = state.packets.remove(index).unwrap();
            state.bytes -= old.size();
            state.dropped += 1;
            if old.kind == VIDEO {
                Self::reject_video(&mut state, old.generation, old.frame);
            }
        }
        if packet.kind == VIDEO && state.rejected_video.is_some() {
            state.dropped += 1;
            return Ok(());
        }
        state.bytes += size;
        state.packets.push_back(packet);
        self.ready.notify_one();
        Ok(())
    }
    fn reject_video(state: &mut QueueState, generation: u64, frame: Option<u16>) {
        if state.rejected_video.is_none() {
            state.rejected_video = frame.map(|frame| (generation, frame));
        }
        let mut dropped = 0;
        state.packets.retain(|packet| {
            let keep = packet.kind != VIDEO;
            if !keep {
                dropped += 1;
            }
            keep
        });
        state.dropped += dropped;
        state.bytes = state.packets.iter().map(Packet::size).sum();
    }
    pub fn take_video_rejection(&self, generation: u64) -> Option<u16> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .rejected_video
            .take()
            .filter(|(source, _)| *source == generation)
            .map(|(_, frame)| frame)
    }
    pub fn discard_media(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.packets.retain(|p| !matches!(p.kind, VIDEO | AUDIO | HAPTICS | CONTROLLER));
        state.bytes = state.packets.iter().map(Packet::size).sum();
        state.rejected_video = None;
    }
    pub fn discard_video(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.packets.retain(|p| p.kind != VIDEO);
        state.bytes = state.packets.iter().map(Packet::size).sum();
        state.rejected_video = None;
    }
    pub fn next_generation(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.packets.clear();
        state.bytes = 0;
        state.rejected_video = None;
    }
    pub fn pop(&self, timeout: Duration) -> Option<Packet> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let (mut state, _) = self
            .ready
            .wait_timeout_while(state, timeout.min(Duration::from_millis(100)), |s| {
                s.packets.is_empty() && !s.closed
            })
            .unwrap_or_else(|e| e.into_inner());
        let packet = state.packets.pop_front()?;
        state.bytes -= packet.size();
        Some(packet)
    }
    pub fn dropped(&self) -> u64 {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).dropped
    }
    pub fn is_closed(&self) -> bool {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).closed
    }
    pub fn close(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.closed = true;
        self.ready.notify_all();
    }
}

/// 所有指针有效期由 lease 管理，释放 lease 后这些借用一同失效。
#[repr(C)]
pub struct PSRCMediaPacket {
    pub kind: u32,
    pub generation: u64,
    pub metadata: *const c_char,
    pub data: *const u8,
    pub length: usize,
    pub lease: *mut c_void,
}
impl PSRCMediaPacket {
    pub fn lease(packet: Packet) -> Self {
        let packet = Box::new(packet);
        Self {
            kind: packet.kind,
            generation: packet.generation,
            metadata: packet.metadata.as_ptr(),
            data: packet.data.as_ptr(),
            length: packet.data.len(),
            lease: Box::into_raw(packet).cast(),
        }
    }
}
#[no_mangle]
pub extern "C" fn psrc_media_clock_ns() -> u64 {
    now_ns()
}
/// # Safety
/// lease 必须由 psrc_mobile_session_poll 返回，且只释放一次。
#[no_mangle]
pub unsafe extern "C" fn psrc_media_packet_free(lease: *mut c_void) {
    if !lease.is_null() {
        drop(Box::from_raw(lease.cast::<Packet>()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn queue_overflow_rejects_video_and_preserves_configuration() {
        let q = PacketQueue::default();
        q.push(Packet::new(VIDEO_CONFIG, 1, json!({"profile":0}), vec![1]))
            .unwrap();
        for frame in 0..255 {
            q.push(Packet::new(VIDEO, 1, json!({"frame":frame}), vec![2]))
                .unwrap();
        }
        q.push(Packet::new(VIDEO, 1, json!({"frame":255}), vec![3]))
            .unwrap();
        assert_eq!(q.pop(Duration::ZERO).unwrap().kind, VIDEO_CONFIG);
        assert!(q.pop(Duration::ZERO).is_none());
        assert_eq!(q.take_video_rejection(1), Some(0));
        assert_eq!(q.take_video_rejection(1), None);
    }
    #[test]
    fn every_packet_kind_preserves_video_recovery_and_blocks_dependent_delivery() {
        for kind in [
            STATUS,
            AUDIO,
            EVENT,
            CREDENTIAL,
            AUTHORIZATION,
            AUDIO_CONFIG,
            VIDEO_CONFIG,
        ] {
            let q = PacketQueue::default();
            for frame in 0..PACKET_LIMIT {
                q.push(Packet::new(VIDEO, 7, json!({"frame":frame}), vec![1]))
                    .unwrap();
            }
            q.push(Packet::new(kind, 7, json!({}), vec![2])).unwrap();
            q.push(Packet::new(VIDEO, 7, json!({"frame":256}), vec![3]))
                .unwrap();
            assert_eq!(q.pop(Duration::ZERO).unwrap().kind, kind);
            assert!(q.pop(Duration::ZERO).is_none(), "kind={kind}");
            assert_eq!(q.take_video_rejection(7), Some(0));
            assert_eq!(q.dropped(), (PACKET_LIMIT + 1) as u64);
            q.push(Packet::new(VIDEO, 7, json!({"frame":257}), vec![4]))
                .unwrap();
            assert_eq!(q.pop(Duration::ZERO).unwrap().frame, Some(257));
        }
    }
    #[test]
    fn rejected_generation_is_cleared_by_pause_and_rebuild() {
        let q = PacketQueue::default();
        q.push(Packet::new(
            VIDEO,
            1,
            json!({"frame":5}),
            vec![0; BYTE_LIMIT + 1],
        ))
        .unwrap();
        q.discard_media();
        assert_eq!(q.take_video_rejection(1), None);
        q.push(Packet::new(
            VIDEO,
            1,
            json!({"frame":6}),
            vec![0; BYTE_LIMIT + 1],
        ))
        .unwrap();
        q.next_generation();
        assert_eq!(q.take_video_rejection(2), None);
        q.push(Packet::new(VIDEO, 2, json!({"frame":1}), vec![1]))
            .unwrap();
        assert_eq!(q.pop(Duration::ZERO).unwrap().generation, 2);
    }
    #[test]
    fn lease_keeps_payload_until_explicit_release() {
        let p = PSRCMediaPacket::lease(Packet::new(VIDEO, 7, json!({"frame":42}), vec![1, 2, 3]));
        unsafe {
            assert_eq!(std::slice::from_raw_parts(p.data, p.length), &[1, 2, 3]);
            assert_eq!(p.generation, 7);
            psrc_media_packet_free(p.lease);
        }
    }
}
