//! H.264 8.2.2 的七类 slice group 地图，动态地图每图片构造一次。
use super::{bounded, invalid, Bits, Result, Sps};
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Groups {
    Static(Vec<u8>),
    Changing {
        kind: u32,
        direction: bool,
        rate: u32,
    },
}
impl Groups {
    pub fn parse(r: &mut Bits<'_>, sps: &Sps) -> Result<Option<Self>> {
        let count = bounded(r, 7)? + 1;
        if count == 1 {
            return Ok(None);
        }
        let kind = bounded(r, 6)?;
        let size = sps.map_units as usize;
        let width = sps.width as usize;
        let mut map = vec![count as u8 - 1; size];
        match kind {
            0 => {
                let mut runs = Vec::new();
                for _ in 0..count {
                    runs.push(bounded(r, size as u32 - 1)? as usize + 1);
                }
                let mut cursor = 0;
                while cursor < size {
                    for (group, &run) in runs.iter().enumerate() {
                        let end = (cursor + run).min(size);
                        map[cursor..end].fill(group as u8);
                        cursor = end;
                    }
                }
            }
            1 => {
                for (i, value) in map.iter_mut().enumerate() {
                    *value =
                        ((i % width + (i / width * count as usize) / 2) % count as usize) as u8;
                }
            }
            2 => {
                let mut rectangles = Vec::new();
                for _ in 1..count {
                    let top = bounded(r, size as u32 - 1)? as usize;
                    let bottom = bounded(r, size as u32 - 1)? as usize;
                    if top / width > bottom / width || top % width > bottom % width {
                        return Err(invalid());
                    }
                    rectangles.push((top, bottom));
                }
                for (group, &(top, bottom)) in rectangles.iter().enumerate().rev() {
                    for y in top / width..=bottom / width {
                        map[y * width + top % width..=y * width + bottom % width].fill(group as u8);
                    }
                }
            }
            3..=5 => {
                if count != 2 {
                    return Err(invalid());
                }
                return Ok(Some(Self::Changing {
                    kind,
                    direction: r.read(1)? != 0,
                    rate: bounded(r, size as u32 - 1)? + 1,
                }));
            }
            _ => {
                if bounded(r, size as u32 - 1)? as usize + 1 != size {
                    return Err(invalid());
                }
                let bits = (32 - (count - 1).leading_zeros()) as usize;
                for value in &mut map {
                    let id = r.read(bits)?;
                    if id >= count {
                        return Err(invalid());
                    }
                    *value = id as u8;
                }
            }
        }
        Ok(Some(Self::Static(map)))
    }
    pub fn cycle(&self, r: &mut Bits<'_>, sps: &Sps) -> Result<u32> {
        if let Self::Changing { rate, .. } = self {
            let max = sps.map_units.div_ceil(*rate);
            let value = r.read((32 - max.leading_zeros()) as usize)?;
            if value > max {
                return Err(invalid());
            }
            Ok(value)
        } else {
            Ok(0)
        }
    }
    pub fn map(&self, sps: &Sps, cycle: u32) -> Result<Vec<u8>> {
        if let Self::Static(map) = self {
            return Ok(map.clone());
        }
        let Self::Changing {
            kind,
            direction,
            rate,
        } = *self
        else {
            unreachable!()
        };
        let size = sps.map_units as usize;
        let zero = (cycle as u64 * rate as u64).min(size as u64) as usize;
        let width = sps.width as usize;
        let height = size / width;
        let dir = u8::from(direction);
        let upper = if direction { size - zero } else { zero };
        let mut map = vec![1; size];
        match kind {
            3 => {
                let d = dir as i32;
                let mut x = (width as i32 - d) / 2;
                let mut y = (height as i32 - d) / 2;
                let (mut left, mut right, mut top, mut bottom) = (x, x, y, y);
                let (mut dx, mut dy) = (d - 1, d);
                let mut filled = 0;
                for _ in 0..size * 16 + 16 {
                    if filled == zero {
                        break;
                    }
                    let index = y as usize * width + x as usize;
                    if map[index] == 1 {
                        map[index] = 0;
                        filled += 1;
                    }
                    if dx == -1 && x == left {
                        left = (left - 1).max(0);
                        x = left;
                        dx = 0;
                        dy = 2 * d - 1;
                    } else if dx == 1 && x == right {
                        right = (right + 1).min(width as i32 - 1);
                        x = right;
                        dx = 0;
                        dy = 1 - 2 * d;
                    } else if dy == -1 && y == top {
                        top = (top - 1).max(0);
                        y = top;
                        dx = 1 - 2 * d;
                        dy = 0;
                    } else if dy == 1 && y == bottom {
                        bottom = (bottom + 1).min(height as i32 - 1);
                        y = bottom;
                        dx = 2 * d - 1;
                        dy = 0;
                    } else {
                        x += dx;
                        y += dy;
                    }
                }
                if filled != zero {
                    return Err(invalid());
                }
            }
            4 => {
                for (i, value) in map.iter_mut().enumerate() {
                    *value = if i < upper { dir } else { 1 - dir };
                }
            }
            _ => {
                for x in 0..width {
                    for y in 0..height {
                        map[y * width + x] = if x * height + y < upper { dir } else { 1 - dir };
                    }
                }
            }
        }
        Ok(map)
    }
}
pub(super) fn map_unit(sps: &Sps, field: Option<bool>, first_mb: u32) -> u32 {
    if sps.frame_only || field.is_some() || sps.mbaff {
        first_mb
    } else {
        first_mb / (2 * sps.width) * sps.width + first_mb % sps.width
    }
}
pub(super) fn starts(sps: &Sps, field: Option<bool>, map: &[u8]) -> [Option<u32>; 8] {
    let mut starts = [None; 8];
    for (unit, &group) in map.iter().enumerate() {
        let first_mb = if sps.frame_only || field.is_some() || sps.mbaff {
            unit as u32
        } else {
            unit as u32 / sps.width * 2 * sps.width + unit as u32 % sps.width
        };
        starts[group as usize].get_or_insert(first_mb);
    }
    starts
}
