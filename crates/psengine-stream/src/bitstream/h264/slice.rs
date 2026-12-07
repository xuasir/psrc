use super::{
    bounded, invalid, signed, unescape, Bits, Identity, Lists, Marking, Mmco, Modification,
    Parameters, Poc, Result,
};
pub(super) fn parse(parameters: &Parameters, nal: &[u8]) -> Result<(Identity, Lists, u32)> {
    if nal.len() < 2 {
        return Err(invalid());
    }
    let idr = nal[0] & 31 == 5;
    let reference = nal[0] & 0x60 != 0;
    let bytes = unescape(&nal[1..]);
    let mut r = Bits::new(&bytes);
    let first_mb = r.ue()?;
    let kind = bounded(&mut r, 9)? % 5;
    if kind > 2 || (idr && (kind != 2 || !reference)) {
        return Err(invalid());
    }
    let pps_id = bounded(&mut r, 255)?;
    let pps = parameters.pps.get(&pps_id).ok_or_else(invalid)?;
    let sps = parameters.sps.get(&pps.sps).ok_or_else(invalid)?;
    let frame_num = r.read(sps.frame_bits as usize)? as u16;
    if idr && frame_num != 0 {
        return Err(invalid());
    }
    let field = if !sps.frame_only && r.read(1)? != 0 {
        Some(r.read(1)? != 0)
    } else {
        None
    };
    let mb_count = if field.is_some() || sps.mbaff {
        sps.map_units
    } else {
        sps.mbs
    };
    if first_mb >= mb_count {
        return Err(invalid());
    }
    let max_pic_num = (1u32 << sps.frame_bits) * if field.is_some() { 2 } else { 1 };
    let max_long_pic_num = if field.is_some() { 31 } else { 15 };
    let idr = if idr {
        Some(bounded(&mut r, 65535)?)
    } else {
        None
    };
    let mut lsb = 0;
    let mut delta = [0; 2];
    match &sps.poc {
        Poc::Lsb(bits) => {
            lsb = r.read(*bits as usize)? as u16;
            if pps.bottom && field.is_none() {
                delta[1] = signed(&mut r, -1_000_000, 1_000_000)?;
            }
        }
        Poc::Cycle { zero: false, .. } => {
            delta[0] = signed(&mut r, -1_000_000, 1_000_000)?;
            if pps.bottom && field.is_none() {
                delta[1] = signed(&mut r, -1_000_000, 1_000_000)?;
            }
        }
        _ => {}
    }
    if pps.redundant && r.ue()? != 0 {
        return Err(invalid());
    }
    if kind == 1 {
        r.skip(1)?;
    }
    let mut active = if kind == 2 { [0, 0] } else { pps.active };
    let count = if kind == 1 { 2 } else { 1 };
    let mut modifications: [Vec<Modification>; 2] = Default::default();
    if kind != 2 {
        if r.read(1)? != 0 {
            for value in active.iter_mut().take(count) {
                *value = bounded(&mut r, 31)? as usize + 1;
            }
        }
        if kind == 0 {
            active[1] = 0;
        }
        for list in modifications.iter_mut().take(count) {
            if r.read(1)? == 0 {
                continue;
            }
            loop {
                let idc = bounded(&mut r, 3)?;
                if idc == 3 {
                    break;
                }
                if list.len() >= 32 {
                    return Err(invalid());
                }
                list.push(match idc {
                    0 => Modification::Sub(bounded(&mut r, max_pic_num - 1)? + 1),
                    1 => Modification::Add(bounded(&mut r, max_pic_num - 1)? + 1),
                    _ => Modification::Long(bounded(&mut r, max_long_pic_num)?),
                });
            }
        }
    }
    if (kind == 0 && pps.weighted) || (kind == 1 && pps.bipred == 1) {
        bounded(&mut r, 7)?;
        if sps.chroma != 0 {
            bounded(&mut r, 7)?;
        }
        for &items in active.iter().take(count) {
            for _ in 0..items {
                if r.read(1)? != 0 {
                    signed(&mut r, -128, 127)?;
                    signed(&mut r, -128, 127)?;
                }
                if sps.chroma != 0 && r.read(1)? != 0 {
                    for _ in 0..2 {
                        signed(&mut r, -128, 127)?;
                        signed(&mut r, -128, 127)?;
                    }
                }
            }
        }
    }
    let marking = if !reference {
        Marking::NonReference
    } else if idr.is_some() {
        Marking::Idr {
            output: r.read(1)? != 0,
            long: r.read(1)? != 0,
        }
    } else if r.read(1)? == 0 {
        Marking::Sliding
    } else {
        let mut ops = Vec::new();
        loop {
            let op = bounded(&mut r, 6)?;
            if op == 0 {
                break;
            }
            if ops.len() >= 64 {
                return Err(invalid());
            }
            let max_diff = max_pic_num - 1;
            ops.push(match op {
                1 => Mmco::ForgetShort(bounded(&mut r, max_diff)? + 1),
                2 => Mmco::ForgetLong(bounded(&mut r, max_long_pic_num)?),
                3 => Mmco::ToLong(bounded(&mut r, max_diff)? + 1, bounded(&mut r, 15)?),
                4 => Mmco::Limit(bounded(&mut r, 16)?),
                5 => Mmco::Reset,
                _ => Mmco::CurrentLong(bounded(&mut r, 15)?),
            });
        }
        Marking::Adaptive(ops)
    };
    if pps.cabac && kind != 2 {
        bounded(&mut r, 2)?;
    }
    signed(&mut r, -128, 127)?;
    if pps.deblock && bounded(&mut r, 2)? != 1 {
        signed(&mut r, -6, 6)?;
        signed(&mut r, -6, 6)?;
    }
    let change_cycle = if let Some(groups) = &pps.groups {
        groups.cycle(&mut r, sps)?
    } else {
        0
    };
    Ok((
        Identity {
            sps: sps.clone(),
            pps: pps_id,
            frame_num,
            kind,
            idr,
            lsb,
            delta,
            marking,
            field,
            change_cycle,
        },
        Lists {
            active,
            modifications,
        },
        first_mb,
    ))
}
