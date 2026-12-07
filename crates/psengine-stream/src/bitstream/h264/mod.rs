//! 标准 H.264 图片身份与有界参数，字段契约见 video.md。
use super::{nals, unescape, valid_nal_header, Analysis, Bits, Dependency};
use crate::{Codec, Result, StreamError};
use std::collections::BTreeMap;
mod groups;
mod parameters;
mod slice;
mod tail;
#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Poc {
    Lsb(u8),
    Cycle {
        zero: bool,
        nonref: i64,
        bottom: i64,
        offsets: Vec<i64>,
    },
    Frames,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sps {
    pub id: u32,
    pub frame_bits: u8,
    pub poc: Poc,
    pub refs: usize,
    pub gaps: bool,
    pub frame_only: bool,
    pub mbaff: bool,
    pub width: u32,
    pub map_units: u32,
    pub mbs: u32,
    pub chroma: u32,
    pub depth: u32,
}
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pps {
    id: u32,
    sps: u32,
    cabac: bool,
    bottom: bool,
    active: [usize; 2],
    weighted: bool,
    bipred: u32,
    deblock: bool,
    redundant: bool,
    groups: Option<groups::Groups>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Modification {
    Sub(u32),
    Add(u32),
    Long(u32),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Mmco {
    ForgetShort(u32),
    ForgetLong(u32),
    ToLong(u32, u32),
    Limit(u32),
    Reset,
    CurrentLong(u32),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Marking {
    NonReference,
    Idr { output: bool, long: bool },
    Sliding,
    Adaptive(Vec<Mmco>),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Identity {
    pub sps: Sps,
    pub pps: u32,
    pub frame_num: u16,
    pub kind: u32,
    pub idr: Option<u32>,
    pub lsb: u16,
    pub delta: [i64; 2],
    pub marking: Marking,
    pub field: Option<bool>,
    pub change_cycle: u32,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Lists {
    pub active: [usize; 2],
    pub modifications: [Vec<Modification>; 2],
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Picture {
    pub identity: Identity,
    pub lists: Vec<Lists>,
}
#[derive(Debug, Clone, Default)]
pub(super) struct Parameters {
    sps: BTreeMap<u32, Sps>,
    pps: BTreeMap<u32, Pps>,
    raw_sps: BTreeMap<u32, Vec<u8>>,
    raw_pps: BTreeMap<u32, Vec<u8>>,
    pub present: bool,
    valid: bool,
}
impl Parameters {
    pub fn configure(&mut self, nals: &[&[u8]]) {
        *self = Self {
            valid: true,
            ..Self::default()
        };
        self.present = nals.iter().any(|n| n[0] & 31 == 8);
        // PPS 可先于 SPS 到达；两轮解析按 ID 关联完整参数。
        for kind in [7, 8] {
            for nal in nals.iter().filter(|n| n[0] & 31 == kind) {
                if nal.len() < 2 || nal[0] & 0x80 != 0 || nal[0] & 0x60 == 0 {
                    self.valid = false;
                    continue;
                }
                let rbsp = unescape(&nal[1..]);
                let result = if kind == 7 {
                    parameters::sps(&rbsp).map(|sps| {
                        let id = sps.id;
                        if self.raw_sps.get(&id).is_some_and(|old| old != &rbsp) {
                            self.valid = false;
                        }
                        self.raw_sps.insert(id, rbsp);
                        self.sps.insert(id, sps);
                    })
                } else {
                    parameters::pps(&rbsp, &self.sps).map(|pps| {
                        let id = pps.id;
                        if self.raw_pps.get(&id).is_some_and(|old| old != &rbsp) {
                            self.valid = false;
                        }
                        self.raw_pps.insert(id, rbsp);
                        self.pps.insert(id, pps);
                    })
                };
                if result.is_err() {
                    self.valid = false;
                }
            }
        }
    }
    pub fn analyze(&self, data: &[u8], generation: u64) -> Analysis {
        let parse = || -> Result<Picture> {
            if !self.valid || data.len() > 4 * 1024 * 1024 {
                return Err(invalid());
            }
            let mut picture: Option<Picture> = None;
            let mut present_groups = 0u8;
            let mut required_groups = 0u8;
            let mut group_map = Vec::new();
            let mut group_starts = [None; 8];
            for (start, end) in nals(data)? {
                let nal = &data[start..end];
                if !valid_nal_header(Codec::H264, nal) {
                    return Err(invalid());
                }
                match nal[0] & 31 {
                    1 | 5 => {
                        let (identity, lists, first_mb) = slice::parse(self, nal)?;
                        if picture.is_none() {
                            let pps = self.pps.get(&identity.pps).ok_or_else(invalid)?;
                            if let Some(groups) = &pps.groups {
                                group_map = groups.map(&identity.sps, identity.change_cycle)?;
                                group_starts =
                                    groups::starts(&identity.sps, identity.field, &group_map);
                            } else {
                                group_starts[0] = Some(0);
                            }
                            for (i, start) in group_starts.iter().enumerate() {
                                if start.is_some() {
                                    required_groups |= 1 << i;
                                }
                            }
                        }
                        let group = if group_map.is_empty() {
                            0
                        } else {
                            let unit = groups::map_unit(&identity.sps, identity.field, first_mb);
                            *group_map.get(unit as usize).ok_or_else(invalid)? as usize
                        };
                        if group_starts[group] == Some(first_mb) {
                            present_groups |= 1 << group;
                        }
                        if let Some(picture) = &mut picture {
                            if picture.identity != identity {
                                return Err(invalid());
                            }
                            picture.lists.push(lists);
                        } else {
                            picture = Some(Picture {
                                identity,
                                lists: vec![lists],
                            });
                        }
                    }
                    2..=4 | 19..=21 => return Err(invalid()),
                    7 | 8 => {
                        if nal[0] & 0x60 == 0 {
                            return Err(invalid());
                        }
                        let bytes = unescape(&nal[1..]);
                        let mut r = Bits::new(&bytes);
                        if nal[0] & 31 == 7 {
                            r.skip(24)?;
                        }
                        let id = r.ue()?;
                        let known = if nal[0] & 31 == 7 {
                            self.raw_sps.get(&id)
                        } else {
                            self.raw_pps.get(&id)
                        };
                        if known != Some(&bytes) {
                            return Err(invalid());
                        }
                    }
                    _ => {}
                }
            }
            if present_groups != required_groups {
                return Err(invalid());
            }
            picture.ok_or_else(invalid)
        };
        match parse() {
            Ok(picture) => Analysis {
                dependency: if picture.identity.kind == 2 {
                    Dependency::Independent
                } else {
                    Dependency::PictureOrder
                },
                parameter_id: Some(picture.identity.pps),
                h264: Some(picture),
                generation,
                ..Analysis::unknown()
            },
            Err(_) => Analysis::unknown(),
        }
    }
}
fn invalid() -> StreamError {
    StreamError::Invalid("H264参数/引用语义")
}
fn bounded(r: &mut Bits<'_>, max: u32) -> Result<u32> {
    let value = r.ue()?;
    if value > max {
        return Err(invalid());
    }
    Ok(value)
}
fn signed(r: &mut Bits<'_>, min: i64, max: i64) -> Result<i64> {
    let value = r.se()?;
    if !(min..=max).contains(&value) {
        return Err(invalid());
    }
    Ok(value)
}
