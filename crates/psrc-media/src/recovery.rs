//! 设备恢复预算和端点筛选；时间由调用者传入，便于验证系统事件边界。
use std::time::{Duration, Instant};

#[derive(Default)]
pub(crate) struct Retry {
    attempts: u32,
    next: Option<Instant>,
    exhausted: bool,
    stable_since: Option<Instant>,
    last_healthy: Option<Instant>,
}
impl Retry {
    pub fn fail(&mut self, now: Instant) -> bool {
        self.stable_since = None;
        self.last_healthy = None;
        if self.attempts >= 3 {
            self.exhausted = true;
            self.next = None;
            return false;
        }
        self.next = Some(now + Duration::from_millis(100 << self.attempts));
        true
    }
    pub fn ready(&self, now: Instant) -> bool {
        !self.exhausted && self.next.is_none_or(|next| now >= next)
    }
    pub fn attempt(&mut self) -> bool {
        let retrying = self.next.take().is_some();
        if retrying {
            self.attempts += 1;
        }
        retrying
    }
    /// 以实际呈现/播放反馈计算稳定期，重建成功后继续保留短期故障预算。
    pub fn healthy(&mut self, now: Instant) {
        if self.attempts == 0 {
            return;
        }
        if self
            .last_healthy
            .is_none_or(|last| now.duration_since(last) > Duration::from_secs(1))
        {
            self.stable_since = Some(now);
        }
        self.last_healthy = Some(now);
        if now.duration_since(*self.stable_since.get_or_insert(now)) >= Duration::from_secs(5) {
            *self = Self::default();
        }
    }
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[derive(Default)]
pub(crate) struct EndpointRoute {
    pub requested: Option<String>,
    pub active: Option<String>,
}
impl EndpointRoute {
    pub fn follows_default(&self) -> bool {
        self.requested.is_none()
    }
    pub fn affected(&self, id: &str) -> bool {
        self.requested.as_deref() == Some(id)
            || self.active.as_deref() == Some(id)
            || self.requested.is_none() && self.active.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_is_bounded_and_waits_for_actual_stability() {
        let start = Instant::now();
        let mut retry = Retry::default();
        let mut time = start;
        for delay in [100, 200, 400] {
            assert!(retry.fail(time));
            assert!(!retry.ready(time + Duration::from_millis(delay - 1)));
            time += Duration::from_millis(delay);
            assert!(retry.ready(time));
            retry.attempt();
            retry.healthy(time);
        }
        assert!(!retry.fail(time));
        assert!(!retry.ready(time + Duration::from_secs(60)));
        retry.reset();
        assert!(retry.ready(time));
        assert!(retry.fail(time));
        time += Duration::from_millis(100);
        retry.attempt();
        retry.healthy(time);
        // 长时间停滞后的一次成功反馈保留预算，持续反馈才能恢复初始退避。
        time += Duration::from_secs(5);
        retry.healthy(time);
        assert!(retry.fail(time));
        assert!(!retry.ready(time + Duration::from_millis(100)));
        time += Duration::from_millis(200);
        assert!(retry.ready(time));
        retry.attempt();
        retry.healthy(time);
        for second in 1..=5 {
            retry.healthy(time + Duration::from_secs(second));
        }
        time += Duration::from_secs(5);
        assert!(retry.fail(time));
        assert!(retry.ready(time + Duration::from_millis(100)));
    }

    #[test]
    fn endpoint_changes_follow_default_or_exact_device_binding() {
        let mut route = EndpointRoute::default();
        assert!(route.follows_default() && route.affected("new-device"));
        route.active = Some("default-device".into());
        assert!(route.affected("default-device"));
        assert!(!route.affected("other-device"));
        route.requested = Some("selected-device".into());
        assert!(!route.follows_default());
        assert!(route.affected("selected-device"));
        route.active = None;
        assert!(!route.affected("other-device"));
    }
}
