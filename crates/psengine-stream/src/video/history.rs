//! 标准HEVC DPB与Tid0锚点分别保留，长期引用按完整POC或唯一低位解析。
use crate::{
    bitstream::{PictureOrder, PictureReference},
    distance, Result, StreamError,
};
#[derive(Clone, Copy)]
struct Picture {
    frame: u16,
    order: PictureOrder,
    poc: i64,
}
#[derive(Default)]
pub(super) struct History {
    pictures: Vec<Picture>,
    anchor: Option<Picture>,
}
impl History {
    pub fn clear(&mut self) {
        self.pictures.clear();
        self.anchor = None;
    }
    pub fn reject(&mut self, frame: u16) {
        self.pictures
            .retain(|p| distance(p.frame, frame).is_ok_and(|d| d < 0));
        if self
            .anchor
            .is_some_and(|p| distance(p.frame, frame).map_or(true, |d| d >= 0))
        {
            self.anchor = self.pictures.iter().rev().find(|p| p.order.anchor).copied();
        }
    }
    pub fn full_poc(&self, order: PictureOrder) -> i64 {
        if order.reset {
            return order.lsb as i64;
        }
        let Some(previous) = self.anchor.filter(|p| p.order.bits == order.bits) else {
            return order.lsb as i64;
        };
        let modulus = 1i64 << order.bits;
        let mut msb = previous.poc - previous.order.lsb as i64;
        if order.lsb < previous.order.lsb && (previous.order.lsb - order.lsb) as i64 >= modulus / 2
        {
            msb += modulus;
        } else if order.lsb > previous.order.lsb
            && (order.lsb - previous.order.lsb) as i64 > modulus / 2
        {
            msb -= modulus;
        }
        msb + order.lsb as i64
    }
    pub fn resolve(&self, order: PictureOrder, target: PictureReference) -> Option<u16> {
        let current = self.full_poc(order);
        let mut found = self.pictures.iter().filter(|p| {
            p.order.bits == order.bits
                && p.poc != current
                && match target {
                    PictureReference::Delta(delta) => p.poc == current + delta as i64,
                    PictureReference::LongTerm {
                        lsb,
                        msb_cycles: Some(cycles),
                    } => {
                        p.poc
                            == current - order.lsb as i64 - ((1i64 << order.bits) * cycles as i64)
                                + lsb as i64
                    }
                    PictureReference::LongTerm {
                        lsb,
                        msb_cycles: None,
                    } => p.order.lsb == lsb,
                }
        });
        let frame = found.next()?.frame;
        found.next().is_none().then_some(frame)
    }
    pub fn candidates(&self, order: PictureOrder) -> Vec<(u16, u16)> {
        let current = self.full_poc(order);
        self.pictures
            .iter()
            .rev()
            .filter_map(|p| {
                let delta = current - p.poc;
                if !(1..=32767).contains(&delta) {
                    return None;
                }
                let target = PictureReference::Delta(-(delta as i32));
                (self.resolve(order, target) == Some(p.frame)).then_some((p.frame, delta as u16))
            })
            .collect()
    }
    pub fn commit(
        &mut self,
        frame: u16,
        order: PictureOrder,
        retained: &[PictureReference],
    ) -> Result<()> {
        let poc = self.full_poc(order);
        let keep: Vec<_> = retained
            .iter()
            .filter_map(|target| self.resolve(order, *target))
            .collect();
        let mut pictures: Vec<_> = self
            .pictures
            .iter()
            .filter(|p| keep.contains(&p.frame))
            .copied()
            .collect();
        if pictures.len() >= 16 {
            return Err(StreamError::Budget("HEVC DPB"));
        }
        let current = Picture { frame, order, poc };
        pictures.push(current);
        self.pictures = pictures;
        if order.anchor {
            self.anchor = Some(current);
        }
        Ok(())
    }
}
