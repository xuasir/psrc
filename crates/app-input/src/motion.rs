//! 角速度与重力的互补姿态融合，依据 controller-hid.md 的几何规则。
use std::time::Instant;

pub struct Motion {
    orientation: [f32; 4],
    gravity: Option<[f32; 3]>,
    last: Option<Instant>,
}
impl Default for Motion {
    fn default() -> Self {
        Self {
            orientation: [0., 0., 0., 1.],
            gravity: None,
            last: None,
        }
    }
}
impl Motion {
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    pub fn update(&mut self, gyro: [f32; 3], accel: [f32; 3], now: Instant) -> [f32; 4] {
        let dt = self
            .last
            .map(|old| now.saturating_duration_since(old).as_secs_f32())
            .unwrap_or(0.);
        self.last = Some(now);
        self.update_with_dt(gyro, accel, dt)
    }
    pub fn update_with_dt(&mut self, mut gyro: [f32; 3], accel: [f32; 3], dt: f32) -> [f32; 4] {
        let length = accel.iter().map(|v| v * v).sum::<f32>().sqrt();
        let [x, y, z, w] = self.orientation;
        if (0.75..=1.25).contains(&length) {
            let measured = accel.map(|v| v / length);
            let reference = *self.gravity.get_or_insert(measured);
            // 将参考重力从世界坐标转回控制器坐标，校正俯仰/横滚漂移。
            let predicted = [
                (1. - 2. * (y * y + z * z)) * reference[0]
                    + 2. * (x * y + z * w) * reference[1]
                    + 2. * (x * z - y * w) * reference[2],
                2. * (x * y - z * w) * reference[0]
                    + (1. - 2. * (x * x + z * z)) * reference[1]
                    + 2. * (y * z + x * w) * reference[2],
                2. * (x * z + y * w) * reference[0]
                    + 2. * (y * z - x * w) * reference[1]
                    + (1. - 2. * (x * x + y * y)) * reference[2],
            ];
            let correction = [
                measured[1] * predicted[2] - measured[2] * predicted[1],
                measured[2] * predicted[0] - measured[0] * predicted[2],
                measured[0] * predicted[1] - measured[1] * predicted[0],
            ];
            for i in 0..3 {
                gyro[i] += 2. * correction[i];
            }
        }
        let dt = dt.clamp(0., 0.05) * 0.5;
        let [gx, gy, gz] = gyro;
        let next = [
            x + (w * gx + y * gz - z * gy) * dt,
            y + (w * gy + z * gx - x * gz) * dt,
            z + (w * gz + x * gy - y * gx) * dt,
            w - (x * gx + y * gy + z * gz) * dt,
        ];
        let norm = next.iter().map(|v| v * v).sum::<f32>().sqrt();
        if norm.is_finite() && norm > 0. {
            self.orientation = next.map(|v| v / norm);
        }
        self.orientation
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gyro_rotation_gravity_correction_and_reset() {
        let mut m = Motion::default();
        m.update_with_dt([0.; 3], [0., 1., 0.], 0.);
        // 动态加速度期间按角速度转动，恢复静止后重力拉回俯仰。
        for _ in 0..100 {
            m.update_with_dt([1., 0., 0.], [0., 2., 0.], 0.01);
        }
        assert!(m.orientation[0] > 0.45);
        for _ in 0..500 {
            m.update_with_dt([0.; 3], [0., 1., 0.], 0.01);
        }
        assert!(m.orientation[0].abs() < 0.001);
        m.reset();
        assert_eq!(
            m.update_with_dt([0.; 3], [1., 0., 0.], 0.),
            [0., 0., 0., 1.]
        );
        for _ in 0..300 {
            m.update_with_dt([0.; 3], [0., 1., 0.], 0.01);
        }
        assert!(m.orientation[2].abs() > 0.70);
        assert!((m.orientation.iter().map(|v| v * v).sum::<f32>() - 1.).abs() < 1e-5);
    }
}
