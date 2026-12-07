//! 音频与触觉副本恢复、去重与排序，依据 audio.md。
use crate::{distance, *};
use std::time::{Duration, Instant};
#[derive(Debug, Clone)]
pub struct AudioLimits {
    pub units: usize,
    pub prefill: usize,
    pub wait: Duration,
}
impl Default for AudioLimits {
    fn default() -> Self {
        Self {
            units: 8,
            prefill: 3,
            wait: Duration::from_millis(20),
        }
    }
}
impl AudioLimits {
    pub fn validate(&self) -> Result<()> {
        if !(1..=64).contains(&self.units)
            || self.prefill == 0
            || self.prefill > self.units
            || self.wait.is_zero()
            || self.wait > Duration::from_secs(1)
        {
            return Err(StreamError::Invalid("音频预算"));
        }
        Ok(())
    }
}
pub struct AudioPacket {
    pub frame: u16,
    pub source: u8,
    pub redundant: u8,
    pub unit_size: u8,
    pub total: u16,
    pub codec: u8,
    pub data: Vec<u8>,
}
pub struct AudioReceiver {
    kind: AudioKind,
    limits: AudioLimits,
    queue: Vec<EncodedAudio>,
    next: Option<u16>,
    started: bool,
    origin: Option<Instant>,
    wrapped: bool,
}
impl AudioReceiver {
    pub fn new(kind: AudioKind, limits: AudioLimits) -> Result<Self> {
        limits.validate()?;
        Ok(Self {
            kind,
            limits,
            queue: Vec::new(),
            next: None,
            started: false,
            origin: None,
            wrapped: false,
        })
    }
    pub fn reset(&mut self) {
        self.queue.clear();
        self.next = None;
        self.started = false;
        self.origin = None;
        self.wrapped = false;
    }
    pub fn push(&mut self, p: AudioPacket, now: Instant) -> Result<Vec<StreamEvent>> {
        if p.codec != 5
            || p.source == 0
            || p.unit_size == 0
            || p.total != p.source as u16 + p.redundant as u16
            || p.source > 15
            || p.redundant > 15
            || p.data.len() != p.total as usize * p.unit_size as usize
        {
            return Err(StreamError::Invalid("音频单元布局"));
        }
        if p.frame >= 32768 {
            self.wrapped = true;
        }
        let mut candidates = Vec::new();
        for i in 0..p.total as usize {
            let recovered = i >= p.source as usize;
            let frame = if recovered {
                let delta = p.redundant as u16 - (i - p.source as usize) as u16;
                if !self.wrapped && p.frame < delta {
                    continue;
                }
                p.frame.wrapping_sub(delta)
            } else {
                p.frame.wrapping_add(i as u16)
            };
            if frame >= 32768 {
                self.wrapped = true;
            }
            if let Some(next) = self.next {
                distance(frame, next)?;
            }
            let size = p.unit_size as usize;
            candidates.push(EncodedAudio {
                frame,
                kind: self.kind,
                codec: p.codec,
                data: p.data[i * size..(i + 1) * size].to_vec(),
                received: now,
                recovered,
            });
        }
        if self.next.is_none() {
            self.next = candidates.iter().map(|c| c.frame).reduce(|a, b| {
                if distance(b, a).is_ok_and(|d| d < 0) {
                    b
                } else {
                    a
                }
            });
            self.origin = Some(now);
        }
        let mut out = self.tick(now);
        for unit in candidates {
            if self
                .next
                .is_some_and(|n| distance(unit.frame, n).is_ok_and(|d| d < 0))
            {
                continue;
            }
            if let Some(i) = self.queue.iter().position(|c| c.frame == unit.frame) {
                if self.queue[i].recovered && !unit.recovered {
                    self.queue[i] = unit;
                }
                continue;
            }
            while self.queue.len() >= self.limits.units {
                self.started = true;
                out.extend(self.advance(now, true));
            }
            self.queue.push(unit);
        }
        if self.queue.len() >= self.limits.prefill {
            self.started = true;
        }
        out.extend(self.tick(now));
        Ok(out)
    }
    pub fn tick(&mut self, now: Instant) -> Vec<StreamEvent> {
        if !self.started
            && self
                .origin
                .is_some_and(|t| now.saturating_duration_since(t) >= self.limits.wait)
        {
            self.started = true;
        }
        let mut out = Vec::new();
        if self.started {
            loop {
                let events = self.advance(now, false);
                if events.is_empty() {
                    break;
                }
                out.extend(events);
            }
        }
        out
    }
    fn advance(&mut self, now: Instant, force: bool) -> Vec<StreamEvent> {
        let Some(next) = self.next else {
            return Vec::new();
        };
        let Some(i) = self
            .queue
            .iter()
            .enumerate()
            .min_by_key(|(_, c)| c.frame.wrapping_sub(next))
            .map(|(i, _)| i)
        else {
            return Vec::new();
        };
        let c = &self.queue[i];
        if c.frame != next {
            if !force && now.saturating_duration_since(c.received) < self.limits.wait {
                return Vec::new();
            }
            let range = LostRange {
                start: next,
                end: c.frame.wrapping_sub(1),
            };
            self.next = Some(c.frame);
            return vec![StreamEvent::AudioLost {
                kind: self.kind,
                range,
            }];
        }
        let unit = self.queue.remove(i);
        self.next = Some(next.wrapping_add(1));
        vec![StreamEvent::Audio(unit)]
    }
}
