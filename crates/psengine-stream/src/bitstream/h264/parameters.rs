use super::{bounded, invalid, signed, tail, BTreeMap, Bits, Poc, Pps, Result, Sps};
pub(super) fn sps(bytes: &[u8]) -> Result<Sps> {
    let mut r = Bits::new(bytes);
    let profile = r.read(8)?;
    if r.read(8)? & 3 != 0 {
        return Err(invalid());
    }
    r.skip(8)?;
    let id = bounded(&mut r, 31)?;
    let mut chroma = 1;
    let mut depth = 8;
    match profile {
        66 | 77 | 88 => {}
        100 | 110 | 122 | 244 | 44 => {
            chroma = bounded(&mut r, 3)?;
            if chroma == 3 && r.read(1)? != 0 {
                return Err(invalid());
            }
            depth += bounded(&mut r, 6)?;
            bounded(&mut r, 6)?;
            r.skip(1)?;
            if r.read(1)? != 0 {
                tail::scaling(&mut r, if chroma == 3 { 12 } else { 8 })?;
            }
        }
        _ => return Err(invalid()),
    }
    let frame_bits = bounded(&mut r, 12)? as u8 + 4;
    let poc = match bounded(&mut r, 2)? {
        0 => Poc::Lsb(bounded(&mut r, 12)? as u8 + 4),
        1 => {
            let zero = r.read(1)? != 0;
            let nonref = signed(&mut r, -1_000_000, 1_000_000)?;
            let bottom = signed(&mut r, -1_000_000, 1_000_000)?;
            let count = bounded(&mut r, 255)?;
            let mut offsets = Vec::new();
            for _ in 0..count {
                offsets.push(signed(&mut r, -1_000_000, 1_000_000)?);
            }
            Poc::Cycle {
                zero,
                nonref,
                bottom,
                offsets,
            }
        }
        _ => Poc::Frames,
    };
    let refs = bounded(&mut r, 16)? as usize;
    let gaps = r.read(1)? != 0;
    let width = bounded(&mut r, 8191)? + 1;
    let height = bounded(&mut r, 8191)? + 1;
    let frame_only = r.read(1)? != 0;
    let mbaff = !frame_only && r.read(1)? != 0;
    let mbs = width * height * if frame_only { 1 } else { 2 };
    if mbs > 262144 {
        return Err(invalid());
    }
    r.skip(1)?;
    if r.read(1)? != 0 {
        for _ in 0..4 {
            bounded(&mut r, 131072)?;
        }
    }
    if r.read(1)? != 0 {
        tail::vui(&mut r, refs)?;
    }
    r.trailing()?;
    Ok(Sps {
        id,
        frame_bits,
        poc,
        refs,
        gaps,
        frame_only,
        mbaff,
        width,
        map_units: width * height,
        mbs,
        chroma,
        depth,
    })
}
pub(super) fn pps(bytes: &[u8], parameters: &BTreeMap<u32, Sps>) -> Result<Pps> {
    let mut r = Bits::new(bytes);
    let id = bounded(&mut r, 255)?;
    let sps = bounded(&mut r, 31)?;
    let sequence = parameters.get(&sps).ok_or_else(invalid)?;
    let cabac = r.read(1)? != 0;
    let bottom = r.read(1)? != 0;
    let groups = super::groups::Groups::parse(&mut r, sequence)?;
    let active = [
        bounded(&mut r, 31)? as usize + 1,
        bounded(&mut r, 31)? as usize + 1,
    ];
    let weighted = r.read(1)? != 0;
    let bipred = r.read(2)?;
    if bipred > 2 {
        return Err(invalid());
    }
    signed(&mut r, -26 - 6 * (sequence.depth as i64 - 8), 25)?;
    signed(&mut r, -26, 25)?;
    signed(&mut r, -12, 12)?;
    let deblock = r.read(1)? != 0;
    r.skip(1)?;
    let redundant = r.read(1)? != 0;
    if r.more_data() {
        let transform = r.read(1)? != 0;
        if r.read(1)? != 0 {
            tail::scaling(
                &mut r,
                6 + if transform {
                    if sequence.chroma == 3 {
                        6
                    } else {
                        2
                    }
                } else {
                    0
                },
            )?;
        }
        signed(&mut r, -12, 12)?;
    }
    r.trailing()?;
    Ok(Pps {
        id,
        sps,
        cabac,
        bottom,
        active,
        weighted,
        bipred,
        deblock,
        redundant,
        groups,
    })
}
