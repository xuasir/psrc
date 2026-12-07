use super::{bounded, invalid, signed, Bits, Result};
pub(super) fn scaling(r: &mut Bits<'_>, count: usize) -> Result<()> {
    for i in 0..count {
        if r.read(1)? == 0 {
            continue;
        }
        let mut last = 8;
        let mut next = 8;
        for _ in 0..if i < 6 { 16 } else { 64 } {
            if next != 0 {
                next = (last + signed(r, -128, 127)?).rem_euclid(256);
            }
            if next != 0 {
                last = next;
            }
        }
    }
    Ok(())
}
fn hrd(r: &mut Bits<'_>) -> Result<()> {
    let count = bounded(r, 31)? + 1;
    r.skip(8)?;
    for _ in 0..count {
        r.ue()?;
        r.ue()?;
        r.skip(1)?;
    }
    r.skip(20)
}
pub(super) fn vui(r: &mut Bits<'_>, refs: usize) -> Result<()> {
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
        bounded(r, 5)?;
        bounded(r, 5)?;
    }
    if r.read(1)? != 0 {
        r.skip(65)?;
    }
    let nal = r.read(1)? != 0;
    if nal {
        hrd(r)?;
    }
    let vcl = r.read(1)? != 0;
    if vcl {
        hrd(r)?;
    }
    if nal || vcl {
        r.skip(1)?;
    }
    r.skip(1)?;
    if r.read(1)? != 0 {
        r.skip(1)?;
        for _ in 0..4 {
            bounded(r, 16)?;
        }
        let reorder = bounded(r, 16)?;
        let dpb = bounded(r, 16)?;
        if dpb < refs as u32 || reorder > dpb {
            return Err(invalid());
        }
    }
    Ok(())
}
