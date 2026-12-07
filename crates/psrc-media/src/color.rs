//! ST.2084 和 HDR10 元数据使用的共用色彩契约。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HdrMetadata {
    pub primaries: [[u16; 2]; 3],
    pub white: [u16; 2],
    pub max_mastering: u32,
    pub min_mastering: u32,
    pub max_cll: u16,
    pub max_fall: u16,
}
impl Default for HdrMetadata {
    fn default() -> Self {
        // 未提供 SEI 时采用 BT.2020/D65、1000nit 的保守静态描述。
        Self {
            primaries: [[35400, 14600], [8500, 39850], [6550, 2300]],
            white: [15635, 16450],
            max_mastering: 10_000_000,
            min_mastering: 1,
            max_cll: 1000,
            max_fall: 400,
        }
    }
}
impl HdrMetadata {
    /// HEVC SEI 最大亮度以 0.0001nit 编码，DXGI 最大亮度使用整数 nit。
    pub fn mastering_max_nits(&self) -> u32 {
        self.max_mastering.div_ceil(10_000)
    }
    pub fn update_hevc(&mut self, bytes: &[u8]) {
        let mut offset = 0;
        while offset + 5 < bytes.len() {
            if !bytes[offset..].starts_with(&[0, 0, 1]) {
                offset += 1;
                continue;
            }
            let start = offset + 3;
            let end = bytes[start..]
                .windows(3)
                .position(|b| b == [0, 0, 1])
                .map_or(bytes.len(), |next| start + next);
            let kind = (bytes[start] >> 1) & 63;
            if matches!(kind, 39 | 40) && end - start >= 2 && end - start <= 4096 {
                let mut rbsp = Vec::with_capacity(end - start);
                let mut zeros = 0;
                for &byte in &bytes[start + 2..end] {
                    if zeros >= 2 && byte == 3 {
                        zeros = 0;
                        continue;
                    }
                    rbsp.push(byte);
                    zeros = if byte == 0 { zeros + 1 } else { 0 };
                }
                self.read_sei(&rbsp);
            }
            offset = end;
        }
    }
    fn read_sei(&mut self, rbsp: &[u8]) {
        let mut offset = 0;
        let extended = |offset: &mut usize| -> Option<usize> {
            let mut value = 0;
            loop {
                let byte = *rbsp.get(*offset)?;
                *offset += 1;
                value += byte as usize;
                if byte != 255 {
                    return Some(value);
                }
            }
        };
        while offset < rbsp.len() {
            let Some(kind) = extended(&mut offset) else {
                return;
            };
            let Some(size) = extended(&mut offset) else {
                return;
            };
            let Some(payload) = rbsp.get(offset..offset + size) else {
                return;
            };
            offset += size;
            let word = |index| u16::from_be_bytes([payload[index], payload[index + 1]]);
            if kind == 137 && size == 24 {
                let coordinates = [[word(8), word(10)], [word(0), word(2)], [word(4), word(6)]];
                let white = [word(12), word(14)];
                let max = u32::from_be_bytes(payload[16..20].try_into().unwrap());
                let min = u32::from_be_bytes(payload[20..24].try_into().unwrap());
                if coordinates
                    .iter()
                    .flatten()
                    .chain(white.iter())
                    .all(|value| *value <= 50000)
                    && (1..=100_000_000).contains(&max)
                    && min <= max
                {
                    self.primaries = coordinates;
                    self.white = white;
                    self.max_mastering = max;
                    self.min_mastering = min;
                }
            } else if kind == 144 && size == 4 {
                self.max_cll = word(0);
                self.max_fall = word(2);
            }
        }
    }
}
pub fn pq_to_nits(code: f64) -> f64 {
    let p = code.clamp(0., 1.).powf(1. / (2523. / 32.));
    ((p - 3424. / 4096.).max(0.) / (2413. / 128. - 2392. / 128. * p)).powf(1. / (2610. / 16384.))
        * 10000.
}
pub fn nits_to_pq(nits: f64) -> f64 {
    let p = (nits.clamp(0., 10000.) / 10000.).powf(2610. / 16384.);
    ((3424. / 4096. + 2413. / 128. * p) / (1. + 2392. / 128. * p)).powf(2523. / 32.)
}
pub fn tone_map_sdr(rgb: [f64; 3]) -> [f64; 3] {
    let rows = [
        [1.66049, -0.58764, -0.07285],
        [-0.12455, 1.13290, -0.00835],
        [-0.01815, -0.10058, 1.11873],
    ];
    let linear: [f64; 3] = std::array::from_fn(|index| {
        rows[index]
            .iter()
            .zip(rgb)
            .map(|(a, b)| a * b)
            .sum::<f64>()
            .max(0.)
            / 100.
    });
    let luma = (linear[0] * 0.2126 + linear[1] * 0.7152 + linear[2] * 0.0722).max(1e-6);
    let mapped = (luma * (1. + luma / 100.) / (1. + luma)).min(1.);
    linear.map(|v| {
        let v = (v * mapped / luma).clamp(0., 1.);
        if v <= 0.0031308 {
            12.92 * v
        } else {
            1.055 * v.powf(1. / 2.4) - 0.055
        }
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pq_reference_luminance_and_sdr_shoulders_are_finite() {
        assert!((nits_to_pq(100.) - 0.508078).abs() < 1e-6);
        for nits in [0., 100., 203., 1000., 10000.] {
            assert!((pq_to_nits(nits_to_pq(nits)) - nits).abs() < 0.001);
            assert!(tone_map_sdr([nits; 3])
                .iter()
                .all(|v| v.is_finite() && (0.0..=1.).contains(v)));
        }
        assert!(tone_map_sdr([1000.; 3])[0] > tone_map_sdr([203.; 3])[0]);
        assert!(tone_map_sdr([100.; 3])
            .windows(2)
            .all(|v| (v[0] - v[1]).abs() < 0.001));
    }
    #[test]
    fn hevc_light_levels_update_and_truncated_sei_preserves_metadata() {
        let mut metadata = HdrMetadata::default();
        assert_eq!(metadata.mastering_max_nits(), 1000);
        metadata.update_hevc(&[0, 0, 1, 78, 1, 144, 4, 0x07, 0xd0, 0x01, 0x90, 0x80]);
        assert_eq!(metadata.max_cll, 2000);
        let previous = metadata;
        metadata.update_hevc(&[0, 0, 1, 78, 1, 137, 24, 1, 2]);
        assert_eq!(metadata, previous);
    }
}
