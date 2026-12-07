use super::*;
impl History {
    pub(super) fn fill_gaps(&mut self, id: &Identity, reference: bool) -> Result<()> {
        let Some(previous) = self.prev_ref else {
            return Ok(());
        };
        let modulus = 1u32 << id.sps.frame_bits;
        if id.frame_num == previous {
            return if reference { Err(invalid()) } else { Ok(()) };
        }
        let mut number = (previous as u32 + 1) % modulus;
        if number == id.frame_num as u32 {
            return Ok(());
        }
        if !id.sps.gaps {
            return Err(invalid());
        }
        // 每次最多推进一个 frame_num 模数；占位帧参与窗口，网络引用保持空值。
        for _ in 0..modulus - 1 {
            if number == id.frame_num as u32 {
                return Ok(());
            }
            let mut gap = id.clone();
            gap.frame_num = number as u16;
            gap.field = None;
            gap.idr = None;
            gap.kind = 2;
            gap.delta = [0, 0];
            gap.marking = Marking::Sliding;
            let offset = self.offset(gap.frame_num, id.sps.frame_bits);
            let orders = if matches!(id.sps.poc, Poc::Lsb(_)) {
                [None, None]
            } else {
                self.order(&gap, offset).0
            };
            let poc = orders.iter().flatten().copied().min();
            let pair = self.allocate()?;
            self.sliding(&gap, pair)?;
            for (bottom, order) in orders.into_iter().enumerate() {
                self.pictures.push(Reference {
                    frame: None,
                    frame_num: gap.frame_num,
                    pair,
                    bottom: bottom == 1,
                    poc: order,
                    picture_poc: poc,
                    long: None,
                });
            }
            self.previous = Some(Previous {
                frame_num: gap.frame_num,
                offset,
            });
            self.prev_ref = Some(gap.frame_num);
            self.last = None;
            number = (number + 1) % modulus;
        }
        Err(invalid())
    }
}
