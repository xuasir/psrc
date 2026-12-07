//! 显式及预测短期引用集，按负向近到远、正向近到远保留规范顺序。
use super::*;
pub(super) fn parse(
    r: &mut Bits<'_>,
    index: usize,
    total: usize,
    previous: &[Vec<Reference>],
) -> Result<(Vec<Reference>, Vec<usize>)> {
    if index > 0 && r.read(1)? != 0 {
        let offset = if index == total {
            bounded_ue(r, index as u32 - 1)? as usize + 1
        } else {
            1
        };
        let reference = previous
            .get(index.checked_sub(offset).ok_or_else(invalid)?)
            .ok_or_else(invalid)?;
        let negative = r.read(1)? != 0;
        let delta = bounded_ue(r, 32766)? as i32 + 1;
        let delta = if negative { -delta } else { delta };
        let mut out = Vec::new();
        for old in reference.iter().map(|v| v.delta).chain(std::iter::once(0)) {
            let used = r.read(1)? != 0;
            let keep = used || r.read(1)? != 0;
            let value = old.checked_add(delta).ok_or_else(invalid)?;
            if keep && value != 0 {
                out.push(Reference { delta: value, used });
            }
        }
        if out.iter().filter(|v| v.delta < 0).count() > 16
            || out.iter().filter(|v| v.delta > 0).count() > 16
            || out.iter().any(|v| v.delta.abs() > 32767)
        {
            return Err(invalid());
        }
        out.sort_by_key(|v| {
            if v.delta < 0 {
                (0, -v.delta)
            } else {
                (1, v.delta)
            }
        });
        Ok((out, Vec::new()))
    } else {
        let negatives = bounded_ue(r, 16)?;
        let positives = bounded_ue(r, 16)?;
        let mut out = Vec::new();
        let mut positions = Vec::new();
        for (count, sign) in [(negatives, -1), (positives, 1)] {
            let mut delta = 0i32;
            for _ in 0..count {
                let step = bounded_ue(r, 32766)? as i32 + 1;
                delta = delta.checked_add(sign * step).ok_or_else(invalid)?;
                if delta.abs() > 32767 {
                    return Err(invalid());
                }
                if sign < 0 {
                    positions.push(r.pos);
                }
                out.push(Reference {
                    delta,
                    used: r.read(1)? != 0,
                });
            }
        }
        Ok((out, positions))
    }
}
