//! 单层范围扩展字段；其他扩展位保持明确的Unknown边界。
use super::*;
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Range {
    transform: Option<u32>,
    cross: bool,
    chroma: Option<(u32, Vec<[i64; 2]>)>,
    pub sao: [u8; 2],
}
pub(super) fn flags(r: &mut Bits<'_>) -> Result<bool> {
    if r.read(1)? == 0 {
        return Ok(false);
    }
    let range = r.read(1)? != 0;
    if r.read(7)? != 0 {
        return Err(invalid());
    }
    Ok(range)
}
pub(super) fn pps(r: &mut Bits<'_>, transform_skip: bool) -> Result<Range> {
    let transform = if transform_skip {
        Some(bounded_ue(r, 3)?)
    } else {
        None
    };
    let cross = r.read(1)? != 0;
    let chroma = if r.read(1)? != 0 {
        let depth = bounded_ue(r, 3)?;
        let count = bounded_ue(r, 5)? + 1;
        let mut offsets = Vec::new();
        for _ in 0..count {
            let pair = [r.se()?, r.se()?];
            if pair.iter().any(|v| !(-12..=12).contains(v)) {
                return Err(invalid());
            }
            offsets.push(pair);
        }
        Some((depth, offsets))
    } else {
        None
    };
    let sao = [bounded_ue(r, 6)? as u8, bounded_ue(r, 6)? as u8];
    Ok(Range {
        transform,
        cross,
        chroma,
        sao,
    })
}
