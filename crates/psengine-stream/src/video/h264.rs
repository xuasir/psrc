//! H264 场级引用共用图片槽，引用与 MMCO 在临时状态中一次提交。
use crate::{
    bitstream::h264::{Identity, Lists, Marking, Mmco, Modification, Picture, Poc},
    Result, StreamError,
};
mod gaps;
mod lists;
mod marking;
#[derive(Debug, Clone)]
struct Reference {
    frame: Option<u16>,
    frame_num: u16,
    pair: u64,
    bottom: bool,
    poc: Option<i64>,
    picture_poc: Option<i64>,
    long: Option<u32>,
}
#[derive(Debug, Clone)]
struct Target {
    indices: Vec<usize>,
    number: i64,
    long: Option<u32>,
    pair: u64,
    bottom: Option<bool>,
    picture_poc: Option<i64>,
}
#[derive(Debug, Clone, Copy)]
struct Previous {
    frame_num: u16,
    offset: i64,
}
#[derive(Clone)]
struct Last {
    identity: Identity,
    pair: u64,
}
#[derive(Default, Clone)]
pub(super) struct History {
    pictures: Vec<Reference>,
    previous: Option<Previous>,
    prev_ref: Option<u16>,
    anchor: Option<(i64, i64)>,
    max_long: Option<u32>,
    synced: bool,
    last: Option<Last>,
    serial: u64,
}
impl History {
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    pub fn accept(&mut self, frame: u16, picture: &Picture) -> Result<Vec<u16>> {
        let mut next = self.clone();
        let id = &picture.identity;
        let paired = next
            .last
            .as_ref()
            .filter(|last| complementary(&last.identity, id))
            .map(|last| last.pair);
        if id.idr.is_some() && paired.is_none() {
            next.clear();
            next.synced = true;
        }
        // 完整 I 图片可作为 RP 启动/恢复点；后续引用仍逐项证明已交付。
        let recovering = !next.synced && id.kind == 2 && id.idr.is_none();
        if !next.synced && id.kind == 2 {
            next.synced = true;
        }
        if !next.synced {
            return Err(invalid());
        }
        let reference = id.marking != Marking::NonReference;
        if id.idr.is_none() && paired.is_none() {
            next.fill_gaps(id, reference)?;
        }
        let offset = next.offset(id.frame_num, id.sps.frame_bits);
        let (orders, msb) = next.order(id, offset);
        let poc = orders.iter().flatten().copied().min().ok_or_else(invalid)?;
        let mut references = Vec::new();
        for lists in &picture.lists {
            for target in next.lists(id, lists, poc)? {
                for index in target.indices {
                    let frame = next.pictures[index].frame.ok_or_else(invalid)?;
                    if !references.contains(&frame) {
                        references.push(frame);
                    }
                }
            }
        }
        let pair = if let Some(pair) = paired {
            pair
        } else {
            next.allocate()?
        };
        let (long, reset) = next.mark(id, pair, recovering)?;
        if reference {
            if next
                .pictures
                .iter()
                .any(|p| p.pair == pair && p.long != long)
            {
                return Err(invalid());
            }
            let frame_num = if reset { 0 } else { id.frame_num };
            if next
                .pictures
                .iter()
                .any(|p| p.pair == pair && p.frame_num != frame_num)
            {
                return Err(invalid());
            }
            if long.is_none()
                && next
                    .pictures
                    .iter()
                    .any(|p| p.pair != pair && p.long.is_none() && p.frame_num == frame_num)
            {
                return Err(invalid());
            }
            let frame_poc = next
                .pictures
                .iter()
                .filter(|p| p.pair == pair)
                .filter_map(|p| p.picture_poc)
                .min()
                .map_or(poc, |old| old.min(poc));
            for entry in next.pictures.iter_mut().filter(|p| p.pair == pair) {
                entry.picture_poc = Some(if reset { 0 } else { frame_poc });
            }
            for (bottom, order) in orders.iter().enumerate() {
                if let Some(order) = order {
                    if next
                        .pictures
                        .iter()
                        .any(|p| p.pair == pair && p.bottom == (bottom == 1))
                    {
                        return Err(invalid());
                    }
                    next.pictures.push(Reference {
                        frame: Some(frame),
                        frame_num,
                        pair,
                        bottom: bottom == 1,
                        poc: Some(if reset { order - poc } else { *order }),
                        picture_poc: Some(if reset { 0 } else { frame_poc }),
                        long,
                    });
                }
            }
            if next.slots() > id.sps.refs.max(1) || next.pictures.len() > 32 {
                return Err(StreamError::Budget("H264 DPB"));
            }
            next.prev_ref = Some(frame_num);
            if matches!(id.sps.poc, Poc::Lsb(_)) {
                next.anchor = Some(if reset {
                    (
                        0,
                        if id.field.is_some() {
                            0
                        } else {
                            orders[0].unwrap() - poc
                        },
                    )
                } else {
                    (msb, id.lsb as i64)
                });
            }
        }
        next.previous = Some(Previous {
            frame_num: if reset { 0 } else { id.frame_num },
            offset: if reset { 0 } else { offset },
        });
        next.last = Some(Last {
            identity: id.clone(),
            pair,
        });
        *self = next;
        Ok(references)
    }
    fn allocate(&mut self) -> Result<u64> {
        self.serial = self
            .serial
            .checked_add(1)
            .ok_or(StreamError::Budget("H264图片代次"))?;
        Ok(self.serial)
    }
    fn slots(&self) -> usize {
        let mut pairs = Vec::new();
        for p in &self.pictures {
            if !pairs.contains(&p.pair) {
                pairs.push(p.pair);
            }
        }
        pairs.len()
    }
    fn offset(&self, frame_num: u16, bits: u8) -> i64 {
        self.previous.map_or(0, |p| {
            p.offset
                + if p.frame_num > frame_num {
                    1i64 << bits
                } else {
                    0
                }
        })
    }
    fn order(&self, id: &Identity, offset: i64) -> ([Option<i64>; 2], i64) {
        let reference = id.marking != Marking::NonReference;
        let (top, bottom, msb) = match &id.sps.poc {
            Poc::Lsb(bits) => {
                let (prev_msb, prev_lsb) = self.anchor.unwrap_or((0, 0));
                let modulus = 1i64 << bits;
                let lsb = id.lsb as i64;
                let msb = if id.idr.is_some() {
                    0
                } else if lsb < prev_lsb && prev_lsb - lsb >= modulus / 2 {
                    prev_msb + modulus
                } else if lsb > prev_lsb && lsb - prev_lsb > modulus / 2 {
                    prev_msb - modulus
                } else {
                    prev_msb
                };
                (msb + lsb, msb + lsb + id.delta[1], msb)
            }
            Poc::Cycle {
                nonref,
                bottom,
                offsets,
                ..
            } => {
                let mut absolute = if offsets.is_empty() {
                    0
                } else {
                    offset + id.frame_num as i64
                };
                if !reference && absolute > 0 {
                    absolute -= 1;
                }
                let mut expected = 0;
                if absolute > 0 {
                    let count = offsets.len() as i64;
                    expected = (absolute - 1) / count * offsets.iter().sum::<i64>()
                        + offsets[..=((absolute - 1) % count) as usize]
                            .iter()
                            .sum::<i64>();
                }
                if !reference {
                    expected += nonref;
                }
                let top = expected + id.delta[0];
                (top, top + bottom + id.delta[1], 0)
            }
            Poc::Frames => {
                let poc = if id.idr.is_some() {
                    0
                } else {
                    2 * (offset + id.frame_num as i64) - i64::from(!reference)
                };
                (poc, poc, 0)
            }
        };
        (
            match id.field {
                None => [Some(top), Some(bottom)],
                Some(false) => [Some(top), None],
                Some(true) => [None, Some(bottom)],
            },
            msb,
        )
    }
    fn targets(&self, id: &Identity, complete: bool) -> Vec<Target> {
        let mut targets: Vec<Target> = Vec::new();
        for (index, p) in self.pictures.iter().enumerate() {
            let wrap = p.frame_num as i64
                - if p.frame_num > id.frame_num {
                    1i64 << id.sps.frame_bits
                } else {
                    0
                };
            let base = p.long.map_or(wrap, |long| long as i64);
            if let Some(bottom) = id.field {
                targets.push(Target {
                    indices: vec![index],
                    number: base * 2 + i64::from(p.bottom == bottom),
                    long: p.long,
                    pair: p.pair,
                    bottom: Some(p.bottom),
                    picture_poc: p.picture_poc.or(p.poc),
                });
            } else if let Some(target) = targets
                .iter_mut()
                .find(|t| t.pair == p.pair && t.long == p.long)
            {
                target.indices.push(index);
            } else {
                targets.push(Target {
                    indices: vec![index],
                    number: base,
                    long: p.long,
                    pair: p.pair,
                    bottom: None,
                    picture_poc: p.picture_poc.or(p.poc),
                });
            }
        }
        if complete && id.field.is_none() {
            targets.retain(|t| t.indices.len() == 2);
        }
        targets
    }
    fn short(&self, id: &Identity, number: i64) -> Result<Target> {
        unique(self.targets(id, false), |t| {
            t.long.is_none() && t.number == number
        })
    }
    fn long(&self, id: &Identity, number: u32) -> Result<Target> {
        unique(self.targets(id, false), |t| {
            t.long.is_some() && t.number == number as i64
        })
    }
}
fn complementary(old: &Identity, new: &Identity) -> bool {
    old.field.is_some()
        && old.field != new.field
        && new.field.is_some()
        && !matches!(&old.marking,Marking::Adaptive(ops) if ops.contains(&Mmco::Reset))
        && old.frame_num == new.frame_num
        && old.sps == new.sps
        && old.pps == new.pps
        && old.idr == new.idr
        && (old.marking == Marking::NonReference) == (new.marking == Marking::NonReference)
        && (old.idr.is_none() || old.marking == new.marking)
}
fn unique(targets: Vec<Target>, predicate: impl Fn(&Target) -> bool) -> Result<Target> {
    let mut found = targets.into_iter().filter(predicate);
    let target = found.next().ok_or_else(invalid)?;
    if found.next().is_some() {
        return Err(invalid());
    }
    Ok(target)
}
fn current_num(id: &Identity) -> i64 {
    if id.field.is_some() {
        2 * id.frame_num as i64 + 1
    } else {
        id.frame_num as i64
    }
}
fn invalid() -> StreamError {
    StreamError::Invalid("H264参考历史")
}
