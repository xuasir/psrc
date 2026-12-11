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

const HISTORY_TAIL_MS: [u64; 4] = [20, 50, 100, 200];

struct HistoryTail {
    packet: ScheduledFeedback,
    sent_at: Instant,
    repeat: usize,
}
impl HistoryTail {
    fn due(&self, now: Instant) -> bool {
        HISTORY_TAIL_MS.get(self.repeat).is_some_and(|ms| {
            now.saturating_duration_since(self.sent_at) >= Duration::from_millis(*ms)
        })
    }
}
pub struct InputScheduler {
    version: TakionVersion,
    current: InputState,
    history: VecDeque<Vec<u8>>,
    pending: VecDeque<Vec<u8>>,
    tail: Option<HistoryTail>,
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
            tail: None,
            state_seq: 0,
            history_seq: 0,
            last: None,
            last_state: None,
            limit,
        })
    }
    pub fn update(&mut self, state: InputState) -> Result<()> {
        let events = transitions(&self.current, &state)?;
        if self.pending.len() + events.len() > self.limit {
            return Err(TakionError::Backpressure);
        }
        for event in events {
            self.history.push_front(event.encode()?);
            let mut payload = Vec::new();
            for encoded in &self.history {
                payload.extend_from_slice(encoded);
            }
            self.pending.push_back(payload);
            // 线上快照含本次事件和最多八个旧事件，最新在前。
            self.history.truncate(8);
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
        if let Some(tail) = self.tail.as_ref().filter(|tail| tail.due(now)) {
            return Ok(Some(tail.packet.clone()));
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
        } else if self
            .pending
            .front()
            .is_some_and(|payload| sent.sequence == self.history_seq && payload == &sent.payload)
        {
            self.pending.pop_front();
            self.history_seq = self.history_seq.wrapping_add(1);
            self.tail = Some(HistoryTail {
                packet: sent.clone(),
                sent_at: now,
                repeat: 0,
            });
        } else if let Some(tail) = self
            .tail
            .as_mut()
            .filter(|t| t.packet == *sent && t.due(now))
        {
            tail.repeat += 1;
            if tail.repeat == HISTORY_TAIL_MS.len() {
                self.tail = None;
            }
        } else {
            return Err(TakionError::InvalidPhase("历史快照已变更"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queued_history_wraps_by_event_and_replaces_the_tail() {
        let mut s = InputScheduler::new(TakionVersion::Ps4, 4).unwrap();
        s.history_seq = u16::MAX;
        let now = Instant::now();
        s.update(InputState {
            buttons: 3,
            ..Default::default()
        })
        .unwrap();
        for sequence in [u16::MAX, 0] {
            let packet = s.next(now).unwrap().unwrap();
            assert_eq!(packet.sequence, sequence);
            s.commit(&packet, now).unwrap();
        }
        assert_eq!(
            s.next(now + Duration::from_millis(20))
                .unwrap()
                .unwrap()
                .sequence,
            0
        );
    }

    #[test]
    fn tail_commit_succeeds_even_after_new_event_enqueued() {
        let mut s = InputScheduler::new(TakionVersion::Ps5, 4).unwrap();
        let now = Instant::now();
        s.update(InputState {
            buttons: 1,
            ..Default::default()
        })
        .unwrap();
        let first = s.next(now).unwrap().unwrap();
        s.commit(&first, now).unwrap();
        let later = now + Duration::from_millis(20);
        let tail = s.next(later).unwrap().unwrap();
        assert_eq!(tail.sequence, first.sequence);
        // 模拟发送尾包期间有新输入入队，提交尾包仍应成功且保留新输入。
        s.update(InputState {
            buttons: 3,
            ..Default::default()
        })
        .unwrap();
        s.commit(&tail, later).unwrap();
        let next = s.next(later).unwrap().unwrap();
        assert_eq!(next.sequence, first.sequence.wrapping_add(1));
    }
}
