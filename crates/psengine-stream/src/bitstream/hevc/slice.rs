//! 标准切片字段与实际L0/L1活动引用，后续像素语法交给平台解码。
use super::super::{Dependency, Patch, PictureOrder, PictureReference};
use super::*;
pub(crate) struct Slice {
    pub pps: u32,
    pub analysis: Option<Analysis>,
}
pub(super) fn parse(
    parameters: &Parameters,
    nal: &[u8],
    start: usize,
    end: usize,
) -> Result<Slice> {
    let bytes = unescape(&nal[2..]);
    let mut r = Bits::new(&bytes);
    let ty = (nal[0] >> 1) & 63;
    let first = r.read(1)? != 0;
    if !matches!(ty,0..=9|16..=21) {
        return Err(invalid());
    }
    if (16..=23).contains(&ty) {
        r.skip(1)?;
    }
    let id = bounded_ue(&mut r, 63)?;
    let pps = parameters.pps.get(&id).ok_or_else(invalid)?;
    let sps = parameters.sps.get(&pps.sps).ok_or_else(invalid)?;
    if pps.range.as_ref().is_some_and(|range| {
        range
            .sao
            .iter()
            .zip(sps.depth)
            .any(|(&scale, depth)| scale > depth.saturating_sub(10))
    }) {
        return Err(invalid());
    }
    let mut dependent = false;
    if !first {
        if pps.dependent {
            dependent = r.read(1)? != 0;
        }
        let address = r.read(sps.address_bits as usize)?;
        if address == 0 || address >= sps.ctbs {
            return Err(invalid());
        }
    }
    if dependent {
        return Ok(Slice {
            pps: id,
            analysis: None,
        });
    }
    r.skip(pps.extra)?;
    let kind = bounded_ue(&mut r, 2)?;
    if (16..=21).contains(&ty) && kind != 2 {
        return Err(invalid());
    }
    if pps.output {
        r.skip(1)?;
    }
    if sps.separate {
        r.skip(2)?;
    }
    let idr = matches!(ty, 19 | 20);
    let lsb = if idr {
        0
    } else {
        r.read(sps.bits as usize)? as u16
    };
    let picture_order = Some(PictureOrder {
        lsb,
        bits: sps.bits,
        anchor: nal[1] & 7 == 1 && !matches!(ty, 6..=9),
        reset: (16..=20).contains(&ty),
    });
    if idr {
        return Ok(Slice {
            pps: id,
            analysis: Some(Analysis {
                dependency: Dependency::Independent,
                picture_order,
                parameter_id: Some(id),
                ..Analysis::unknown()
            }),
        });
    }
    let from_sps = r.read(1)? != 0;
    let (set, positions) = if from_sps {
        let index = r.read(width(sps.sets.len() as u32))? as usize;
        (sps.sets.get(index).ok_or_else(invalid)?.clone(), Vec::new())
    } else {
        sets::parse(&mut r, sps.sets.len(), sps.sets.len(), &sps.sets)?
    };
    let long = long_term::parse(&mut r, sps)?;
    let retained: Vec<_> = set
        .iter()
        .map(|v| PictureReference::Delta(v.delta))
        .chain(long.iter().map(|v| v.0))
        .collect();
    if sps.temporal {
        r.skip(1)?;
    }
    if sps.sao {
        r.skip(1)?;
        if sps.chroma != 0 && !sps.separate {
            r.skip(1)?;
        }
    }
    if kind == 2 {
        return Ok(Slice {
            pps: id,
            analysis: Some(Analysis {
                dependency: Dependency::Independent,
                picture_order,
                retained,
                parameter_id: Some(id),
                ..Analysis::unknown()
            }),
        });
    }
    let mut active = pps.active;
    if r.read(1)? != 0 {
        active[0] = bounded_ue(&mut r, 15)? as usize + 1;
        if kind == 0 {
            active[1] = bounded_ue(&mut r, 15)? as usize + 1;
        }
    }
    let used: Vec<_> = set.iter().filter(|v| v.used).collect();
    let long_used: Vec<_> = long.iter().filter(|v| v.1).map(|v| v.0).collect();
    if used.is_empty() && long_used.is_empty() {
        return Err(invalid());
    }
    let list0: Vec<_> = used
        .iter()
        .map(|v| PictureReference::Delta(v.delta))
        .chain(long_used.iter().copied())
        .collect();
    let list1: Vec<_> = used
        .iter()
        .filter(|v| v.delta > 0)
        .chain(used.iter().filter(|v| v.delta < 0))
        .map(|v| PictureReference::Delta(v.delta))
        .chain(long_used.iter().copied())
        .collect();
    let mut picture_references = Vec::new();
    let mut modified = false;
    for (count, list) in [
        (active[0], &list0),
        (if kind == 0 { active[1] } else { 0 }, &list1),
    ] {
        if count == 0 {
            continue;
        }
        let change = pps.lists && list.len() > 1 && r.read(1)? != 0;
        modified |= change;
        for index in 0..count {
            let position = if change {
                r.read(width(list.len() as u32))? as usize
            } else {
                index % list.len()
            };
            let target = *list.get(position).ok_or_else(invalid)?;
            if !picture_references.contains(&target) {
                picture_references.push(target);
            }
        }
    }
    let references: Vec<_> = picture_references
        .iter()
        .filter_map(|v| {
            if let PictureReference::Delta(delta) = v {
                Some(*delta)
            } else {
                None
            }
        })
        .collect();
    let dependency = match picture_references[0] {
        PictureReference::Delta(delta) if delta < 0 => Dependency::Previous((-delta) as u16),
        _ => Dependency::PictureOrder,
    };
    // 修复只允许单个默认L0的显式负向集合，复杂列表保持原子失败。
    let patches = if !positions.is_empty()
        && kind == 1
        && active[0] == 1
        && !modified
        && long.is_empty()
        && set.iter().all(|v| v.delta < 0)
    {
        vec![Patch {
            start: start + 2,
            end,
            rbsp: bytes,
            used: positions,
            deltas: set.iter().map(|v| v.delta).collect(),
            header: [nal[0], nal[1]],
            standard: true,
        }]
    } else {
        Vec::new()
    };
    Ok(Slice {
        pps: id,
        analysis: Some(Analysis {
            dependency,
            patches,
            picture_order,
            references,
            picture_references,
            retained,
            parameter_id: Some(id),
            ..Analysis::unknown()
        }),
    })
}
