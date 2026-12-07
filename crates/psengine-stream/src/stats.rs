//! 有界序号窗口在报告截止时确认网络丢失，FEC 恢复独立计数。
use crate::{distance, Result};
use std::collections::BTreeSet;
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NetworkStats {
    pub received: u64,
    pub lost: u64,
    pub recovered: u64,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CongestionReport {
    pub actual: NetworkStats,
    pub reported_received: u16,
    pub reported_lost: u16,
}
#[derive(Default)]
pub struct SequenceWindow {
    base: Option<u16>,
    high: usize,
    seen: BTreeSet<usize>,
    pending: NetworkStats,
}
impl SequenceWindow {
    pub fn observe(&mut self, seq: u16) -> Result<()> {
        let base = *self.base.get_or_insert(seq);
        let d = distance(seq, base)?;
        if d < 0 {
            return Ok(());
        }
        let d = d as usize;
        if d >= 4096 {
            self.commit_prefix(d - 2048);
            return self.observe(seq);
        }
        self.high = self.high.max(d + 1);
        self.seen.insert(d);
        Ok(())
    }
    fn commit_prefix(&mut self, n: usize) {
        let received = self.seen.range(..n).count();
        self.pending.received += received as u64;
        self.pending.lost += (n - received) as u64;
        self.seen = self
            .seen
            .iter()
            .filter_map(|&i| (i >= n).then(|| i - n))
            .collect();
        self.high = self.high.saturating_sub(n);
        self.base = self.base.map(|b| b.wrapping_add(n as u16));
    }
    pub fn finish(&mut self) -> NetworkStats {
        if self.high > 0 {
            self.commit_prefix(self.high);
        }
        std::mem::take(&mut self.pending)
    }
}
pub fn report(actual: NetworkStats, max_loss: Option<f64>) -> CongestionReport {
    let total = actual.received.saturating_add(actual.lost);
    let lost = if let Some(cap) = max_loss.filter(|c| c.is_finite()) {
        actual
            .lost
            .min((total as f64 * cap.clamp(0., 1.)).floor() as u64)
    } else {
        actual.lost
    };
    let received = total.saturating_sub(lost);
    let (r, l) = if total > 65535 {
        let l = ((lost as u128 * 65535) / total as u128) as u16;
        (65535 - l, l)
    } else {
        (received as u16, lost as u16)
    };
    CongestionReport {
        actual,
        reported_received: r,
        reported_lost: l,
    }
}
