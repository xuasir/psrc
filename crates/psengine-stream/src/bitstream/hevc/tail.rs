//! 跳过标准VUI/HRD字段，使参数扩展标志具有确定位置；循环受层数与CPB预算约束。
use super::*;
pub(super) fn vui(r: &mut Bits<'_>, layers: usize) -> Result<()> {
    if r.read(1)? != 0 && r.read(8)? == 255 {
        r.skip(32)?;
    }
    if r.read(1)? != 0 {
        r.skip(1)?;
    }
    if r.read(1)? != 0 {
        r.skip(4)?;
        if r.read(1)? != 0 {
            r.skip(24)?;
        }
    }
    if r.read(1)? != 0 {
        r.ue()?;
        r.ue()?;
    }
    r.skip(3)?;
    if r.read(1)? != 0 {
        for _ in 0..4 {
            r.ue()?;
        }
    }
    if r.read(1)? != 0 {
        r.skip(64)?;
        if r.read(1)? != 0 {
            r.ue()?;
        }
        if r.read(1)? != 0 {
            hrd(r, layers)?;
        }
    }
    if r.read(1)? != 0 {
        r.skip(3)?;
        for _ in 0..5 {
            r.ue()?;
        }
    }
    Ok(())
}
fn hrd(r: &mut Bits<'_>, layers: usize) -> Result<()> {
    let nal = r.read(1)? != 0;
    let vcl = r.read(1)? != 0;
    let mut subpicture = false;
    if nal || vcl {
        subpicture = r.read(1)? != 0;
        if subpicture {
            r.skip(19)?;
        }
        r.skip(8)?;
        if subpicture {
            r.skip(4)?;
        }
        r.skip(15)?;
    }
    for _ in 0..=layers {
        let general = r.read(1)? != 0;
        let fixed = general || r.read(1)? != 0;
        let low_delay = if fixed {
            r.ue()?;
            false
        } else {
            r.read(1)? != 0
        };
        let count = if low_delay { 0 } else { bounded_ue(r, 31)? };
        for enabled in [nal, vcl] {
            if enabled {
                for _ in 0..=count {
                    r.ue()?;
                    r.ue()?;
                    if subpicture {
                        r.ue()?;
                        r.ue()?;
                    }
                    r.skip(1)?;
                }
            }
        }
    }
    Ok(())
}
