#![allow(dead_code)]
//! 长时字段独立编码；cycles为线上增量，在两个引用组内分别累加。
use super::hevc::*;
#[derive(Clone, Copy)]
pub struct LongTerm {
    pub value: u32,
    pub used: bool,
    pub cycles: Option<u32>,
}
pub fn sps_long(entries: &[(u32, bool)], range: bool) -> Vec<u8> {
    sps_long_options(entries, range, 0, 8)
}
pub fn sps_long_options(entries: &[(u32, bool)], range: bool, profile: u32, depth: u32) -> Vec<u8> {
    let mut w = prefix_options(0, profile, depth);
    w.ue(0);
    w.flag(true);
    w.ue(entries.len() as u32);
    for &(lsb, used) in entries {
        w.bits(lsb, 4);
        w.flag(used);
    }
    for _ in 0..3 {
        w.flag(false);
    }
    w.flag(range);
    if range {
        w.bits(0x80, 8);
        w.bits(0x155, 9);
    }
    w.nal(33)
}
pub fn long_header(entries: &[(u32, bool)], active: u32, lists: bool) -> Vec<u8> {
    let mut bytes = sps_long(entries, false);
    bytes.extend(pps(0, 0, active, lists));
    bytes
}
pub fn long_slice(
    poc: u32,
    kind: u32,
    short: &[(u32, bool)],
    sps_count: usize,
    sps: &[LongTerm],
    explicit: &[LongTerm],
    modified: Option<&[u32]>,
) -> Vec<u8> {
    let mut w = Writer::default();
    w.flag(true);
    w.ue(0);
    w.ue(kind);
    w.bits(poc, 4);
    w.flag(false);
    rps(&mut w, short, &[]);
    if sps_count > 0 {
        w.ue(sps.len() as u32);
    }
    w.ue(explicit.len() as u32);
    for (index, item) in sps.iter().chain(explicit).enumerate() {
        if index < sps.len() {
            if sps_count > 1 {
                w.bits(
                    item.value,
                    (usize::BITS - (sps_count - 1).leading_zeros()) as usize,
                );
            }
        } else {
            w.bits(item.value, 4);
            w.flag(item.used);
        }
        w.flag(item.cycles.is_some());
        if let Some(cycle) = item.cycles {
            w.ue(cycle);
        }
    }
    if kind != 2 {
        w.flag(false);
    } // 默认活动数量。
    if let Some(indices) = modified {
        let total = short.iter().filter(|v| v.1).count()
            + sps.iter().filter(|v| v.used).count()
            + explicit.iter().filter(|v| v.used).count();
        let bits = usize::BITS - (total - 1).leading_zeros();
        w.flag(true);
        for &index in indices {
            w.bits(index, bits as usize);
        }
        if kind == 0 {
            w.flag(false);
        }
    }
    w.nal(1)
}
pub fn range_pps(transform_skip: bool, count: u32, scale: u32) -> Vec<u8> {
    let mut w = pps_prefix(0, 0, 1, false, transform_skip);
    w.flag(true);
    w.bits(0x80, 8);
    if transform_skip {
        w.ue(0);
    }
    w.flag(true);
    w.flag(true);
    w.ue(0);
    w.ue(count - 1);
    for _ in 0..count {
        w.ue(1);
        w.ue(2);
    } // cb=+1，cr=-1。
    w.ue(scale);
    w.ue(scale);
    w.nal(34)
}
