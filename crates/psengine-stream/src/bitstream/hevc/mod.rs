//! H.265参数关联与有界前缀；字段范围见 video.md。
use super::{unescape, Analysis, Bits};
use crate::{Result, StreamError};
use std::collections::BTreeMap;
mod extensions;
mod long_term;
mod sets;
mod slice;
mod tail;
pub(super) use slice::Slice;
#[derive(Debug, Clone, PartialEq, Eq)]
struct Reference {
    delta: i32,
    used: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
struct Sps {
    id: u32,
    bits: u8,
    address_bits: u8,
    ctbs: u32,
    separate: bool,
    chroma: u32,
    sao: bool,
    temporal: bool,
    long_term: bool,
    long: Vec<(u16, bool)>,
    depth: [u8; 2],
    range: Option<u16>,
    sets: Vec<Vec<Reference>>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pps {
    id: u32,
    sps: u32,
    dependent: bool,
    output: bool,
    extra: usize,
    active: [usize; 2],
    lists: bool,
    range: Option<extensions::Range>,
}
#[derive(Debug, Clone, Default)]
pub(super) struct Parameters {
    sps: BTreeMap<u32, Sps>,
    pps: BTreeMap<u32, Pps>,
    pub present: bool,
    valid: bool,
}
impl Parameters {
    pub fn configure(&mut self, nals: &[&[u8]]) {
        *self = Self {
            valid: true,
            ..Self::default()
        };
        for nal in nals {
            let kind = (nal[0] >> 1) & 63;
            if kind == 34 {
                self.present = true;
            }
            if matches!(kind, 33 | 34)
                && (nal.len() < 2 || nal[0] & 0x81 != 0 || nal[1] & 7 == 0 || nal[1] >> 3 != 0)
            {
                self.valid = false;
                continue;
            }
            if nal.len() < 2 {
                continue;
            }
            match (nal[0] >> 1) & 63 {
                33 => match sps(&unescape(&nal[2..])) {
                    Ok(value) => {
                        if self.sps.get(&value.id).is_some_and(|old| old != &value) {
                            self.valid = false;
                        }
                        self.sps.insert(value.id, value);
                    }
                    Err(_) => self.valid = false,
                },
                34 => {
                    self.present = true;
                    match pps(&unescape(&nal[2..])) {
                        Ok(value) => {
                            if self.pps.get(&value.id).is_some_and(|old| old != &value) {
                                self.valid = false;
                            }
                            self.pps.insert(value.id, value);
                        }
                        Err(_) => self.valid = false,
                    }
                }
                _ => {}
            }
        }
    }
    pub fn slice(&self, nal: &[u8], start: usize, end: usize) -> Result<Slice> {
        if !self.valid || nal[0] & 1 != 0 || nal[1] >> 3 != 0 {
            return Err(invalid());
        }
        slice::parse(self, nal, start, end)
    }
}
fn invalid() -> StreamError {
    StreamError::Invalid("HEVC参数/引用语义")
}
fn bounded_ue(r: &mut Bits<'_>, max: u32) -> Result<u32> {
    let value = r.ue()?;
    if value > max {
        return Err(invalid());
    }
    Ok(value)
}
fn width(count: u32) -> usize {
    if count <= 1 {
        0
    } else {
        (32 - (count - 1).leading_zeros()) as usize
    }
}
fn scaling(r: &mut Bits<'_>) -> Result<()> {
    for size in 0..4 {
        for _ in (0..6).step_by(if size == 3 { 3 } else { 1 }) {
            if r.read(1)? == 0 {
                bounded_ue(r, 6)?;
            } else {
                if size > 1 {
                    r.se()?;
                }
                for _ in 0..if size == 0 { 16 } else { 64 } {
                    r.se()?;
                }
            }
        }
    }
    Ok(())
}
fn sps(bytes: &[u8]) -> Result<Sps> {
    let mut r = Bits::new(bytes);
    r.skip(4)?;
    let layers = r.read(3)? as usize;
    if layers > 6 {
        return Err(invalid());
    }
    r.skip(1 + 3)?;
    let profile = r.read(5)?;
    if profile > 4 {
        return Err(invalid());
    }
    r.skip(88)?;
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
    let id = bounded_ue(&mut r, 15)?;
    let chroma = bounded_ue(&mut r, 3)?;
    let separate = chroma == 3 && r.read(1)? != 0;
    let x = bounded_ue(&mut r, 65535)?;
    let y = bounded_ue(&mut r, 65535)?;
    if x == 0 || y == 0 {
        return Err(invalid());
    }
    if r.read(1)? != 0 {
        for _ in 0..4 {
            r.ue()?;
        }
    }
    let depth = [
        bounded_ue(&mut r, 8)? as u8 + 8,
        bounded_ue(&mut r, 8)? as u8 + 8,
    ];
    let bits = (bounded_ue(&mut r, 12)? + 4) as u8;
    let ordering = r.read(1)? != 0;
    for _ in if ordering { 0 } else { layers }..=layers {
        bounded_ue(&mut r, 16)?;
        bounded_ue(&mut r, 16)?;
        r.ue()?;
    }
    let min = bounded_ue(&mut r, 3)? + 3;
    let diff = bounded_ue(&mut r, 3)?;
    if min + diff > 6 {
        return Err(invalid());
    }
    let ctb = 1 << (min + diff);
    let ctbs = x.div_ceil(ctb) * y.div_ceil(ctb);
    for _ in 0..4 {
        bounded_ue(&mut r, 16)?;
    }
    if r.read(1)? != 0 && r.read(1)? != 0 {
        scaling(&mut r)?;
    }
    r.skip(1)?;
    let sao = r.read(1)? != 0;
    if r.read(1)? != 0 {
        r.skip(8)?;
        bounded_ue(&mut r, 3)?;
        bounded_ue(&mut r, 3)?;
        r.skip(1)?;
    }
    let count = bounded_ue(&mut r, 64)? as usize;
    let mut sets = Vec::new();
    for index in 0..count {
        sets.push(sets::parse(&mut r, index, count, &sets)?.0);
    }
    let long_term = r.read(1)? != 0;
    let mut long = Vec::new();
    if long_term {
        let count = bounded_ue(&mut r, 32)?;
        for _ in 0..count {
            long.push((r.read(bits as usize)? as u16, r.read(1)? != 0));
        }
    }
    let temporal = r.read(1)? != 0;
    r.skip(1)?; // strong_intra_smoothing_enabled_flag。
    if r.read(1)? != 0 {
        tail::vui(&mut r, layers)?;
    }
    let range = if extensions::flags(&mut r)? {
        Some(r.read(9)? as u16)
    } else {
        None
    };
    r.trailing()?;
    Ok(Sps {
        id,
        bits,
        address_bits: width(ctbs) as u8,
        ctbs,
        separate,
        chroma,
        sao,
        temporal,
        long_term,
        long,
        depth,
        range,
        sets,
    })
}
fn pps(bytes: &[u8]) -> Result<Pps> {
    let mut r = Bits::new(bytes);
    let id = bounded_ue(&mut r, 63)?;
    let sps = bounded_ue(&mut r, 15)?;
    let dependent = r.read(1)? != 0;
    let output = r.read(1)? != 0;
    let extra = r.read(3)? as usize;
    r.skip(2)?;
    let active = [
        bounded_ue(&mut r, 15)? as usize + 1,
        bounded_ue(&mut r, 15)? as usize + 1,
    ];
    r.se()?;
    r.skip(1)?;
    let transform_skip = r.read(1)? != 0;
    if r.read(1)? != 0 {
        bounded_ue(&mut r, 16)?;
    }
    r.se()?;
    r.se()?;
    r.skip(4)?;
    let tiles = r.read(1)? != 0;
    r.skip(1)?;
    if tiles {
        let columns = bounded_ue(&mut r, 63)?;
        let rows = bounded_ue(&mut r, 63)?;
        if r.read(1)? == 0 {
            for _ in 0..columns + rows {
                bounded_ue(&mut r, 65535)?;
            }
        }
        r.skip(1)?;
    }
    r.skip(1)?;
    if r.read(1)? != 0 {
        r.skip(1)?;
        if r.read(1)? == 0 {
            r.se()?;
            r.se()?;
        }
    }
    if r.read(1)? != 0 {
        scaling(&mut r)?;
    }
    let lists = r.read(1)? != 0;
    bounded_ue(&mut r, 16)?;
    r.skip(1)?;
    let range = if extensions::flags(&mut r)? {
        Some(extensions::pps(&mut r, transform_skip)?)
    } else {
        None
    };
    r.trailing()?;
    Ok(Pps {
        id,
        sps,
        dependent,
        output,
        extra,
        active,
        lists,
        range,
    })
}
