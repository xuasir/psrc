//! 长时引用的SPS选择、显式低位与两组MSB周期累积。
use super::super::PictureReference;
use super::*;
pub(super) fn parse(r: &mut Bits<'_>, sps: &Sps) -> Result<Vec<(PictureReference, bool)>> {
    if !sps.long_term {
        return Ok(Vec::new());
    }
    let from_sps = if sps.long.is_empty() {
        0
    } else {
        bounded_ue(r, sps.long.len() as u32)? as usize
    };
    let explicit = bounded_ue(r, 32)? as usize;
    if from_sps + explicit > 32 {
        return Err(invalid());
    }
    let mut out = Vec::new();
    let mut previous = 0u32;
    for index in 0..from_sps + explicit {
        let (lsb, used) = if index < from_sps {
            let id = r.read(width(sps.long.len() as u32))? as usize;
            *sps.long.get(id).ok_or_else(invalid)?
        } else {
            (r.read(sps.bits as usize)? as u16, r.read(1)? != 0)
        };
        let present = r.read(1)? != 0;
        let cycles = if present {
            let delta = r.ue()?;
            let value = if index == 0 || index == from_sps {
                delta
            } else {
                previous.checked_add(delta).ok_or_else(invalid)?
            };
            previous = value;
            Some(value)
        } else {
            None
        };
        out.push((
            PictureReference::LongTerm {
                lsb,
                msb_cycles: cycles,
            },
            used,
        ));
    }
    Ok(out)
}
