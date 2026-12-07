use super::*;
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledFeedback {
    pub state: bool,
    pub sequence: u16,
    pub payload: Vec<u8>,
}
pub struct InputScheduler {
    version: TakionVersion,
    current: InputState,
    history: VecDeque<HistoryEvent>,
    pending: VecDeque<Vec<u8>>,
    state_seq: u16,
    history_seq: u16,
    last: Option<Instant>,
    last_state: Option<Vec<u8>>,
    limit: usize,
}
impl InputScheduler {
    pub fn new(version: TakionVersion, limit: usize) -> Result<Self> {
        if version == TakionVersion::Probe || !(2..=64).contains(&limit) {
            return Err(TakionError::InvalidConfig("输入调度"));
        }
        Ok(Self {
            version,
            current: InputState::default(),
            history: VecDeque::new(),
            pending: VecDeque::new(),
            state_seq: 0,
            history_seq: 0,
            last: None,
            last_state: None,
            limit,
        })
    }
    pub fn update(&mut self, state: InputState) -> Result<()> {
        let events = transitions(&self.current, &state)?;
        let chunks = events.len().div_ceil(12);
        if self.pending.len() + chunks > self.limit {
            return Err(TakionError::Backpressure);
        }
        for chunk in events.chunks(12) {
            for e in chunk {
                self.history.push_front(e.clone());
            }
            let mut payload = Vec::new();
            for e in &self.history {
                payload.extend(e.encode()?);
            }
            self.pending.push_back(payload);
            self.history.truncate(4);
        }
        self.current = state;
        Ok(())
    }
    pub fn next(&self, now: Instant) -> Result<Option<ScheduledFeedback>> {
        if let Some(payload) = self.pending.front() {
            return Ok(Some(ScheduledFeedback {
                state: false,
                sequence: self.history_seq,
                payload: payload.clone(),
            }));
        }
        let payload = self.current.encode(self.version)?;
        let due = self
            .last
            .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_millis(8))
            && (self.last_state.as_ref() != Some(&payload)
                || self.last.is_none_or(|t| {
                    now.saturating_duration_since(t) >= Duration::from_millis(200)
                }));
        Ok(due.then_some(ScheduledFeedback {
            state: true,
            sequence: self.state_seq,
            payload,
        }))
    }
    /// 只对实际发送的快照提交；失败后 next 返回同一报文与序号。
    pub fn commit(&mut self, sent: &ScheduledFeedback, now: Instant) -> Result<()> {
        if sent.state {
            if sent.sequence != self.state_seq
                || sent.payload != self.current.encode(self.version)?
            {
                return Err(TakionError::InvalidPhase("输入快照已变更"));
            }
            self.state_seq = self.state_seq.wrapping_add(1);
            self.last_state = Some(sent.payload.clone());
            self.last = Some(now);
        } else {
            if sent.sequence != self.history_seq || self.pending.front() != Some(&sent.payload) {
                return Err(TakionError::InvalidPhase("历史快照已变更"));
            }
            self.pending.pop_front();
            self.history_seq = self.history_seq.wrapping_add(1);
        }
        Ok(())
    }
}
