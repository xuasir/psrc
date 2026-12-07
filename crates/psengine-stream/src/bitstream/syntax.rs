//! 有界Annex-B、RBSP位读取与参考SPS前缀。
use crate::{Codec, Result, StreamError};
pub(super) struct Bits<'a> {
    bytes: &'a [u8],
    pub(super) pos: usize,
}
impl<'a> Bits<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }
    pub(super) fn read(&mut self, n: usize) -> Result<u32> {
        if n > 32 || self.pos.saturating_add(n) > self.bytes.len() * 8 {
            return Err(StreamError::Invalid("RBSP 截断"));
        }
        let mut v = 0;
        for _ in 0..n {
            v = (v << 1) | ((self.bytes[self.pos / 8] >> (7 - self.pos % 8)) & 1) as u32;
            self.pos += 1;
        }
        Ok(v)
    }
    pub(super) fn skip(&mut self, n: usize) -> Result<()> {
        if self.pos.saturating_add(n) > self.bytes.len() * 8 {
            return Err(StreamError::Invalid("RBSP 截断"));
        }
        self.pos += n;
        Ok(())
    }
    pub(super) fn ue(&mut self) -> Result<u32> {
        let mut n = 0;
        while self.read(1)? == 0 {
            n += 1;
            if n > 31 {
                return Err(StreamError::Invalid("Exp-Golomb 超限"));
            }
        }
        Ok(((1u64 << n) - 1 + self.read(n)? as u64) as u32)
    }
    pub(super) fn se(&mut self) -> Result<i64> {
        let u = self.ue()? as i64;
        Ok(if u % 2 == 1 { (u + 1) / 2 } else { -u / 2 })
    }
    pub(super) fn more_data(&self) -> bool {
        let end = self.bytes.len() * 8;
        if self.pos >= end || self.bytes[self.pos / 8] & (1 << (7 - self.pos % 8)) == 0 {
            return true;
        }
        (self.pos + 1..end).any(|bit| self.bytes[bit / 8] & (1 << (7 - bit % 8)) != 0)
    }
    pub(super) fn trailing(&mut self) -> Result<()> {
        if self.read(1)? != 1 {
            return Err(StreamError::Invalid("RBSP终止位"));
        }
        while self.pos % 8 != 0 {
            if self.read(1)? != 0 {
                return Err(StreamError::Invalid("RBSP对齐位"));
            }
        }
        if self.bytes[self.pos / 8..].iter().any(|v| *v != 0) {
            return Err(StreamError::Invalid("参数尾部数据"));
        }
        self.pos = self.bytes.len() * 8;
        Ok(())
    }
}
pub(super) fn unescape(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    let mut zero = 0;
    for (i, &v) in b.iter().enumerate() {
        if zero >= 2 && v == 3 && b.get(i + 1).is_some_and(|&n| n <= 3) {
            zero = 0;
            continue;
        }
        out.push(v);
        zero = if v == 0 { zero + 1 } else { 0 };
    }
    out
}
pub(super) fn escape(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    let mut zero = 0;
    for &v in b {
        if zero >= 2 && v <= 3 {
            out.push(3);
            zero = 0;
        }
        out.push(v);
        zero = if v == 0 { zero + 1 } else { 0 };
    }
    out
}
pub(super) fn nals(b: &[u8]) -> Result<Vec<(usize, usize)>> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= b.len() {
        let len = if b[i..].starts_with(&[0, 0, 0, 1]) {
            4
        } else if b[i..].starts_with(&[0, 0, 1]) {
            3
        } else {
            0
        };
        if len > 0 {
            if starts.len() >= 256 {
                return Err(StreamError::Budget("NAL 数量"));
            }
            starts.push((i, i + len));
            i += len;
        } else {
            i += 1;
        }
    }
    Ok(starts
        .iter()
        .enumerate()
        .filter_map(|(i, &(_, start))| {
            let end = starts.get(i + 1).map_or(b.len(), |s| s.0);
            (start < end).then_some((start, end))
        })
        .collect())
}
pub(super) fn valid_nal_header(codec: Codec, nal: &[u8]) -> bool {
    !nal.is_empty()
        && nal[0] & 0x80 == 0
        && (codec == Codec::H264 || nal.len() >= 2 && nal[1] & 7 != 0)
}
pub(super) fn h264_sps(b: &[u8]) -> Result<u8> {
    let mut r = Bits::new(b);
    let profile = r.read(8)?;
    r.skip(16)?;
    r.ue()?;
    if [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135].contains(&profile) {
        let chroma = r.ue()?;
        if chroma > 3 {
            return Err(StreamError::Invalid("H264 chroma"));
        }
        if chroma == 3 {
            r.skip(1)?;
        }
        r.ue()?;
        r.ue()?;
        r.skip(1)?;
        if r.read(1)? != 0 {
            for i in 0..if chroma == 3 { 12 } else { 8 } {
                if r.read(1)? != 0 {
                    let mut last = 8i64;
                    let mut next = 8i64;
                    for _ in 0..if i < 6 { 16 } else { 64 } {
                        if next != 0 {
                            next = (last + r.se()?).rem_euclid(256);
                        }
                        if next != 0 {
                            last = next;
                        }
                    }
                }
            }
        }
    }
    let bits = r
        .ue()?
        .checked_add(4)
        .ok_or(StreamError::Invalid("H264 frame bits"))?;
    if !(4..=16).contains(&bits) {
        return Err(StreamError::Invalid("H264 frame bits"));
    }
    Ok(bits as u8)
}
pub(super) fn hevc_sps(b: &[u8]) -> Result<u8> {
    let mut r = Bits::new(b);
    r.skip(4)?;
    let layers = r.read(3)? as usize;
    if layers > 6 {
        return Err(StreamError::Invalid("HEVC sublayers"));
    }
    r.skip(1 + 96)?;
    let mut sub = Vec::new();
    for _ in 0..layers {
        sub.push((r.read(1)? != 0, r.read(1)? != 0));
    }
    if layers > 0 {
        r.skip((8 - layers) * 2)?;
    }
    for (profile, level) in sub {
        if profile {
            r.skip(88)?;
        }
        if level {
            r.skip(8)?;
        }
    }
    r.ue()?;
    let chroma = r.ue()?;
    if chroma > 3 {
        return Err(StreamError::Invalid("HEVC chroma"));
    }
    if chroma == 3 {
        r.skip(1)?;
    }
    r.ue()?;
    r.ue()?;
    if r.read(1)? != 0 {
        for _ in 0..4 {
            r.ue()?;
        }
    }
    r.ue()?;
    r.ue()?;
    let bits = r
        .ue()?
        .checked_add(4)
        .ok_or(StreamError::Invalid("HEVC POC bits"))?;
    if !(4..=16).contains(&bits) {
        return Err(StreamError::Invalid("HEVC POC bits"));
    }
    Ok(bits as u8)
}
