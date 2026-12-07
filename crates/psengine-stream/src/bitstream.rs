//! 有界 Annex-B/RBSP 与 RP slice 依赖，依据 video.md。
use crate::{Codec, Result, StreamError};
pub(crate) mod h264;
mod hevc;
mod syntax;
use syntax::{escape, h264_sps, hevc_sps, nals, unescape, valid_nal_header, Bits};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dependency {
    Independent,
    Previous(u16),
    PictureOrder,
    Unknown,
}
#[derive(Debug, Clone)]
pub struct Analysis {
    pub dependency: Dependency,
    patches: Vec<Patch>,
    picture_order: Option<PictureOrder>,
    references: Vec<i32>,
    picture_references: Vec<PictureReference>,
    retained: Vec<PictureReference>,
    parameter_id: Option<u32>,
    generation: u64,
    pub(crate) h264: Option<h264::Picture>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureOrder {
    pub lsb: u16,
    pub bits: u8,
    pub(crate) anchor: bool,
    pub(crate) reset: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PictureReference {
    Delta(i32),
    LongTerm { lsb: u16, msb_cycles: Option<u32> },
}
impl Analysis {
    fn unknown() -> Self {
        Self {
            dependency: Dependency::Unknown,
            patches: Vec::new(),
            picture_order: None,
            references: Vec::new(),
            picture_references: Vec::new(),
            retained: Vec::new(),
            parameter_id: None,
            generation: 0,
            h264: None,
        }
    }
    pub fn picture_order(&self) -> Option<PictureOrder> {
        self.picture_order
    }
    pub fn reference_deltas(&self) -> &[i32] {
        &self.references
    }
    pub fn picture_references(&self) -> &[PictureReference] {
        &self.picture_references
    }
    pub(crate) fn retained(&self) -> &[PictureReference] {
        &self.retained
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
struct Patch {
    start: usize,
    end: usize,
    rbsp: Vec<u8>,
    used: Vec<usize>,
    deltas: Vec<i32>,
    header: [u8; 2],
    standard: bool,
}
#[derive(Debug, Clone)]
pub struct Bitstream {
    codec: Codec,
    bits: Option<u8>,
    parameters: hevc::Parameters,
    h264_parameters: h264::Parameters,
    rp_compatible: bool,
    generation: u64,
}
impl Bitstream {
    pub fn new(codec: Codec, header: &[u8]) -> Self {
        let mut s = Self {
            codec,
            bits: None,
            parameters: Default::default(),
            h264_parameters: Default::default(),
            rp_compatible: false,
            generation: 0,
        };
        s.configure(header);
        s
    }
    pub fn new_rp_compatible(codec: Codec, header: &[u8]) -> Self {
        let mut parser = Self::new(codec, header);
        parser.rp_compatible = true;
        parser
    }
    pub fn configure(&mut self, header: &[u8]) {
        self.bits = None;
        self.generation = self.generation.wrapping_add(1);
        self.parameters = Default::default();
        self.h264_parameters = Default::default();
        if header.len() > 65536 {
            return;
        }
        {
            let slices = nals(header).unwrap_or_default();
            let nals: Vec<_> = slices
                .iter()
                .map(|&(start, end)| &header[start..end])
                .collect();
            if self.codec == Codec::H264 {
                self.h264_parameters.configure(&nals);
            } else {
                self.parameters.configure(&nals);
            }
        }
        for (start, end) in nals(header).unwrap_or_default() {
            let nal = &header[start..end];
            if !valid_nal_header(self.codec, nal) {
                continue;
            }
            let parsed = match self.codec {
                Codec::H264 if nal[0] & 31 == 7 => h264_sps(&unescape(&nal[1..])),
                Codec::Hevc | Codec::HevcHdr if nal.len() >= 2 && (nal[0] >> 1) & 63 == 33 => {
                    hevc_sps(&unescape(&nal[2..]))
                }
                _ => continue,
            };
            if let Ok(bits) = parsed {
                self.bits = Some(bits);
            }
        }
    }
    pub fn frame_bits(&self) -> Option<u8> {
        self.bits
    }
    pub fn analyze(&self, data: &[u8]) -> Analysis {
        if self.standard_h264() {
            return self.h264_parameters.analyze(data, self.generation);
        }
        let unknown = || Analysis {
            dependency: Dependency::Unknown,
            patches: Vec::new(),
            ..Analysis::unknown()
        };
        let mut dependency = None;
        let mut patches = Vec::new();
        let mut picture_order = None;
        let mut references = Vec::new();
        let mut picture_references = Vec::new();
        let mut retained = Vec::new();
        let mut parameter_id = None;
        let mut picture_header = None;
        let mut repairable = true;
        let standard = self.codec != Codec::H264 && self.parameters.present && !self.rp_compatible;
        let Ok(nals) = nals(data) else {
            return unknown();
        };
        for (start, end) in nals {
            let nal = &data[start..end];
            if !valid_nal_header(self.codec, nal) {
                return unknown();
            }
            let ty = if self.codec == Codec::H264 {
                nal[0] & 31
            } else {
                (nal[0] >> 1) & 63
            };
            let vcl = if self.codec == Codec::H264 {
                (1..=5).contains(&ty) || (19..=21).contains(&ty)
            } else {
                ty <= 31
            };
            if vcl && nal.len() < if self.codec == Codec::H264 { 2 } else { 3 } {
                return unknown();
            }
            let analysis = if standard && vcl {
                let header = [nal[0], nal[1]];
                if picture_header.is_some_and(|old| old != header) {
                    return unknown();
                }
                picture_header = Some(header);
                let slice = match self.parameters.slice(nal, start, end) {
                    Ok(slice) => slice,
                    Err(_) => return unknown(),
                };
                let Some(analysis) = slice.analysis else {
                    if dependency.is_none() || parameter_id != Some(slice.pps) {
                        return unknown();
                    }
                    continue;
                };
                if parameter_id.is_some()
                    && (parameter_id != analysis.parameter_id
                        || picture_order != analysis.picture_order
                        || picture_references != analysis.picture_references
                        || retained != analysis.retained)
                {
                    return unknown();
                }
                picture_order = analysis.picture_order;
                references = analysis.references.clone();
                picture_references = analysis.picture_references.clone();
                retained = analysis.retained.clone();
                parameter_id = analysis.parameter_id;
                analysis
            } else {
                match self.codec {
                    Codec::H264 if ty == 5 => Analysis {
                        dependency: Dependency::Independent,
                        patches: Vec::new(),
                        ..Analysis::unknown()
                    },
                    Codec::H264 if ty == 1 => match self.h264(nal) {
                        Ok(a) => a,
                        Err(_) => return unknown(),
                    },
                    Codec::H264 if (2..=4).contains(&ty) || (19..=21).contains(&ty) => {
                        return unknown()
                    }
                    Codec::H264 => continue,
                    _ if ty <= 31 && nal.len() < 2 => return unknown(),
                    _ if (16..=23).contains(&ty) => Analysis {
                        dependency: Dependency::Independent,
                        patches: Vec::new(),
                        ..Analysis::unknown()
                    },
                    _ if ty == 1 => match self.hevc(start, end, nal) {
                        Ok(a) => a,
                        Err(_) => return unknown(),
                    },
                    _ if ty <= 31 => return unknown(),
                    _ => continue,
                }
            };
            // 一个编码单元的全部切片共同决定依赖，未知切片保持整体回退。
            if (analysis.dependency == Dependency::Unknown && !(standard && !references.is_empty()))
                || dependency.is_some_and(|d| d != analysis.dependency)
            {
                return unknown();
            }
            dependency = Some(analysis.dependency);
            repairable &= !analysis.patches.is_empty();
            patches.extend(analysis.patches);
        }
        if !repairable {
            patches.clear();
        }
        Analysis {
            dependency: dependency.unwrap_or(Dependency::Unknown),
            patches,
            picture_order,
            references,
            picture_references,
            retained,
            parameter_id,
            generation: self.generation,
            h264: None,
        }
    }
    pub(crate) fn standard_h264(&self) -> bool {
        self.codec == Codec::H264 && self.h264_parameters.present && !self.rp_compatible
    }
    fn h264(&self, nal: &[u8]) -> Result<Analysis> {
        let b = unescape(&nal[1..]);
        let mut r = Bits::new(&b);
        r.ue()?; // first_mb 在非首切片同样属于位置字段。
        let ty = r.ue()?;
        r.ue()?;
        r.read(self.bits.ok_or(StreamError::Invalid("H264 SPS 待配置"))? as usize)?;
        if ty == 2 || ty == 7 {
            return Ok(Analysis {
                dependency: Dependency::Independent,
                patches: Vec::new(),
                ..Analysis::unknown()
            });
        }
        if ty != 0 && ty != 5 {
            return Ok(Analysis {
                dependency: Dependency::Unknown,
                patches: Vec::new(),
                ..Analysis::unknown()
            });
        }
        if r.read(1)? != 0 && r.read(1)? != 0 {
            r.ue()?;
        }
        let mut delta = 0;
        if r.read(1)? != 0 {
            let mut ended = false;
            for _ in 0..3 {
                match r.ue()? {
                    0 => {
                        delta = r.ue()?;
                    }
                    3 => {
                        ended = true;
                        break;
                    }
                    _ => {
                        return Ok(Analysis {
                            dependency: Dependency::Unknown,
                            patches: Vec::new(),
                            ..Analysis::unknown()
                        })
                    }
                }
            }
            if !ended {
                return Ok(Analysis {
                    dependency: Dependency::Unknown,
                    patches: Vec::new(),
                    ..Analysis::unknown()
                });
            }
        }
        if delta >= 32767 {
            return Err(StreamError::Invalid("H264 参考距离"));
        }
        Ok(Analysis {
            dependency: Dependency::Previous(delta as u16 + 1),
            patches: Vec::new(),
            ..Analysis::unknown()
        })
    }
    fn hevc(&self, start: usize, end: usize, nal: &[u8]) -> Result<Analysis> {
        let b = unescape(&nal[2..]);
        let mut r = Bits::new(&b);
        let first = r.read(1)? != 0;
        r.ue()?;
        if !first {
            r.ue()?;
        } // RP 兼容切片地址字段，见 video.md。
        let ty = r.ue()?;
        if ty == 2 {
            return Ok(Analysis {
                dependency: Dependency::Independent,
                patches: Vec::new(),
                ..Analysis::unknown()
            });
        }
        if ty != 1 {
            return Ok(Analysis {
                dependency: Dependency::Unknown,
                patches: Vec::new(),
                ..Analysis::unknown()
            });
        }
        r.read(self.bits.ok_or(StreamError::Invalid("HEVC SPS 待配置"))? as usize)?;
        if r.read(1)? != 0 {
            return Ok(Analysis {
                dependency: Dependency::Unknown,
                patches: Vec::new(),
                ..Analysis::unknown()
            });
        }
        let negatives = r.ue()? as usize;
        let positives = r.ue()? as usize;
        if negatives > 16 || positives > 16 {
            return Err(StreamError::Invalid("HEVC RPS 数量"));
        }
        let mut used = Vec::new();
        let mut reference = None;
        for i in 0..negatives {
            r.ue()?;
            let pos = r.pos;
            if r.read(1)? != 0 && reference.is_none() {
                reference = Some(i as u16 + 1);
            }
            used.push(pos);
        }
        let mut future_used = false;
        for _ in 0..positives {
            r.ue()?;
            future_used |= r.read(1)? != 0;
        }
        if future_used {
            return Ok(Analysis {
                dependency: Dependency::Unknown,
                patches: Vec::new(),
                ..Analysis::unknown()
            });
        }
        Ok(Analysis {
            dependency: reference.map_or(Dependency::Unknown, Dependency::Previous),
            patches: vec![Patch {
                start: start + 2,
                end,
                rbsp: b,
                used,
                deltas: Vec::new(),
                header: [nal[0], nal[1]],
                standard: false,
            }],
            ..Analysis::unknown()
        })
    }
    pub fn repair(&self, data: &[u8], analysis: &Analysis, distance: u16) -> Option<Vec<u8>> {
        distance.checked_sub(1)?;
        if analysis.generation != self.generation {
            return None;
        }
        if analysis.patches.is_empty() || data.len() > 4 * 1024 * 1024 {
            return None;
        }
        // 同代次的其他解析器也需重新证明当前参数语义与所有切片可修复。
        let current = self.analyze(data);
        if current.patches != analysis.patches
            || current.picture_order != analysis.picture_order
            || current.references != analysis.references
            || current.picture_references != analysis.picture_references
            || current.retained != analysis.retained
            || current.parameter_id != analysis.parameter_id
        {
            return None;
        }
        let mut cursor = 0;
        let mut replacements = Vec::new();
        let mut size = data.len();
        // 先验证全部切片与目标位，再一次构造完整单元，失败保持调用者输入。
        for patch in &analysis.patches {
            let target = if patch.standard {
                patch
                    .deltas
                    .iter()
                    .position(|&delta| delta == -(distance as i32))?
            } else {
                distance as usize - 1
            };
            if patch.start < 2 || data.get(patch.start - 2..patch.start)? != patch.header {
                return None;
            }
            if target >= patch.used.len()
                || patch.start < cursor
                || patch.start > patch.end
                || patch.end > data.len()
                || unescape(&data[patch.start..patch.end]) != patch.rbsp
            {
                return None;
            }
            let mut b = patch.rbsp.clone();
            for (i, &bit) in patch.used.iter().enumerate().take(target + 1) {
                let mask = 1 << (7 - bit % 8);
                if i == target {
                    b[bit / 8] |= mask;
                } else {
                    b[bit / 8] &= !mask;
                }
            }
            let encoded = escape(&b);
            size = size
                .checked_sub(patch.end - patch.start)?
                .checked_add(encoded.len())?;
            if size > 4 * 1024 * 1024 {
                return None;
            }
            replacements.push((patch.start, patch.end, encoded));
            cursor = patch.end;
        }
        let mut out = Vec::with_capacity(size);
        cursor = 0;
        for (start, end, encoded) in replacements {
            out.extend_from_slice(&data[cursor..start]);
            out.extend(encoded);
            cursor = end;
        }
        out.extend_from_slice(&data[cursor..]);
        Some(out)
    }
}
