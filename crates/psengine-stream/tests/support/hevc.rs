#![allow(dead_code)]
//! 按H.265公开字段独立构造最小SPS/PPS与切片，和参考运行向量分别验收。
#[derive(Default)]
pub struct Writer(Vec<bool>);
impl Writer {
    pub fn bits(&mut self, value: u32, count: usize) {
        for bit in (0..count).rev() {
            self.0.push(value & (1 << bit) != 0);
        }
    }
    pub fn flag(&mut self, value: bool) {
        self.0.push(value);
    }
    pub fn ue(&mut self, value: u32) {
        let code = value as u64 + 1;
        let bits = 64 - code.leading_zeros() as usize;
        for _ in 1..bits {
            self.flag(false);
        }
        for bit in (0..bits).rev() {
            self.flag(code & (1 << bit) != 0);
        }
    }
    pub fn nal(mut self, kind: u8) -> Vec<u8> {
        self.flag(true);
        while self.0.len() % 8 != 0 {
            self.flag(false);
        }
        let mut out = vec![0, 0, 0, 1, kind << 1, 1];
        let mut zeros = 0;
        for bits in self.0.chunks(8) {
            let mut byte = 0;
            for (i, bit) in bits.iter().enumerate() {
                byte |= u8::from(*bit) << (7 - i);
            }
            if zeros >= 2 && byte <= 3 {
                out.push(3);
                zeros = 0;
            }
            out.push(byte);
            zeros = if byte == 0 { zeros + 1 } else { 0 };
        }
        out
    }
}
pub fn rps(w: &mut Writer, negative: &[(u32, bool)], positive: &[(u32, bool)]) {
    w.ue(negative.len() as u32);
    w.ue(positive.len() as u32);
    for &(delta_minus_one, used) in negative.iter().chain(positive) {
        w.ue(delta_minus_one);
        w.flag(used);
    }
}
pub fn prefix(id: u32) -> Writer {
    prefix_options(id, 0, 8)
}
pub fn prefix_options(id: u32, profile: u32, depth: u32) -> Writer {
    let mut w = Writer::default();
    w.bits(0, 4);
    w.bits(0, 3);
    w.flag(true);
    w.bits(profile, 8);
    w.bits(0, 32);
    w.bits(0, 32);
    w.bits(0, 24);
    w.ue(id);
    w.ue(1);
    w.ue(128);
    w.ue(128);
    w.flag(false);
    w.ue(depth - 8);
    w.ue(depth - 8);
    w.ue(0); // 4位POC。
    w.flag(false);
    w.ue(15);
    w.ue(0);
    w.ue(0);
    w.ue(0);
    w.ue(3); // 64x64 CTB，图片共4个CTB，地址2位。
    for _ in 0..4 {
        w.ue(0);
    }
    w.flag(false);
    w.flag(false);
    w.flag(false);
    w.flag(false);
    w
}
pub fn sps(id: u32, sets: &[Vec<(u32, bool)>]) -> Vec<u8> {
    let mut w = prefix(id);
    w.ue(sets.len() as u32);
    for (index, set) in sets.iter().enumerate() {
        if index > 0 {
            w.flag(false);
        }
        rps(&mut w, set, &[]);
    }
    w.flag(false);
    w.flag(false);
    w.flag(false);
    w.flag(false);
    w.flag(false);
    w.nal(33)
}
pub fn extended_sps() -> Vec<u8> {
    let mut w = prefix(0);
    w.ue(0);
    for _ in 0..4 {
        w.flag(false);
    }
    w.flag(true);
    w.bits(0x80, 8);
    w.nal(33)
}
pub fn predicted_header() -> Vec<u8> {
    let mut w = prefix(0);
    w.ue(2);
    rps(&mut w, &[(0, true), (0, true)], &[]);
    w.flag(true);
    w.flag(false);
    w.ue(0);
    for _ in 0..3 {
        w.flag(true);
    }
    for _ in 0..5 {
        w.flag(false);
    }
    let mut header = w.nal(33);
    header.extend(pps(0, 0, 1, false));
    header
}
pub fn predicted_b_slice(poc: u32) -> Vec<u8> {
    let mut w = Writer::default();
    w.flag(true);
    w.ue(0);
    w.ue(0);
    w.bits(poc, 4);
    w.flag(true);
    w.bits(1, 1);
    w.flag(false);
    w.nal(1)
}
pub fn explicit_with_sets(poc: u32, negative: &[(u32, bool)]) -> Vec<u8> {
    let mut w = Writer::default();
    w.flag(true);
    w.ue(0);
    w.ue(1);
    w.bits(poc, 4);
    w.flag(false);
    w.flag(false); // slice RPS 为显式，SPS已有集合时带预测标志。
    rps(&mut w, negative, &[]);
    w.flag(false);
    w.nal(1)
}
pub fn modified_slice(invalid: bool) -> Vec<u8> {
    let mut w = Writer::default();
    w.flag(true);
    w.ue(0);
    w.ue(1);
    w.bits(5, 4);
    w.flag(false);
    rps(&mut w, &[(0, true), (0, true), (0, true)], &[]);
    w.flag(true);
    w.ue(1); // override 两个L0引用。
    w.flag(true);
    w.bits(if invalid { 3 } else { 2 }, 2);
    w.bits(0, 2);
    w.nal(1)
}
pub fn pps(id: u32, sps: u32, active: u32, lists: bool) -> Vec<u8> {
    pps_with_extension(id, sps, active, lists, false)
}
pub fn pps_with_extension(id: u32, sps: u32, active: u32, lists: bool, extension: bool) -> Vec<u8> {
    let mut w = pps_prefix(id, sps, active, lists, false);
    w.flag(extension);
    if extension {
        w.bits(0x80, 8);
    }
    w.nal(34)
}
pub fn pps_prefix(id: u32, sps: u32, active: u32, lists: bool, transform_skip: bool) -> Writer {
    let mut w = Writer::default();
    w.ue(id);
    w.ue(sps);
    w.flag(true);
    w.flag(false);
    w.bits(0, 3);
    w.flag(false);
    w.flag(false);
    w.ue(active - 1);
    w.ue(0);
    w.ue(0);
    w.flag(false);
    w.flag(transform_skip);
    w.flag(false);
    w.ue(0);
    w.ue(0);
    for _ in 0..8 {
        w.flag(false);
    }
    w.flag(false);
    w.flag(lists);
    w.ue(0);
    w.flag(false);
    w
}
pub fn header(active: u32, sets: &[Vec<(u32, bool)>]) -> Vec<u8> {
    let mut bytes = sps(0, sets);
    bytes.extend(pps(0, 0, active, false));
    bytes
}
pub fn slice(
    pps: u32,
    poc: u32,
    first: bool,
    kind: u32,
    negative: &[(u32, bool)],
    from_sps: bool,
) -> Vec<u8> {
    let mut w = Writer::default();
    w.flag(first);
    w.ue(pps);
    if !first {
        w.flag(false);
        w.bits(2, 2);
    }
    w.ue(kind);
    w.bits(poc, 4);
    w.flag(from_sps);
    if !from_sps {
        rps(&mut w, negative, &[]);
    }
    if kind != 2 {
        w.flag(false);
    }
    w.nal(1)
}
pub fn dependent(pps: u32) -> Vec<u8> {
    let mut w = Writer::default();
    w.flag(false);
    w.ue(pps);
    w.flag(true);
    w.bits(2, 2);
    w.nal(1)
}
pub fn intra_sps_slice(poc: u32, index: u32, count: u32) -> Vec<u8> {
    let mut w = Writer::default();
    w.flag(true);
    w.ue(0);
    w.ue(2);
    w.bits(poc, 4);
    w.flag(true);
    w.bits(index, (32 - (count - 1).leading_zeros()) as usize);
    w.nal(1)
}
