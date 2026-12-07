use super::*;
impl History {
    pub(super) fn sliding(&mut self, id: &Identity, pair: u64) -> Result<()> {
        if self.pictures.iter().any(|p| p.pair == pair) {
            return Ok(());
        }
        // 标准滑动窗口为 max(1, max_num_ref_frames)，允许全 I 帧的零参考声明。
        while self.slots() >= id.sps.refs.max(1) {
            let oldest = self
                .pictures
                .iter()
                .filter(|p| p.long.is_none())
                .min_by_key(|p| {
                    p.frame_num as i64
                        - if p.frame_num > id.frame_num {
                            1i64 << id.sps.frame_bits
                        } else {
                            0
                        }
                })
                .map(|p| p.pair)
                .ok_or(StreamError::Budget("H264长期DPB"))?;
            self.pictures
                .retain(|p| p.pair != oldest || p.long.is_some());
        }
        Ok(())
    }
    pub(super) fn mark(
        &mut self,
        id: &Identity,
        pair: u64,
        recovering: bool,
    ) -> Result<(Option<u32>, bool)> {
        let mut current = None;
        let mut reset = false;
        match &id.marking {
            Marking::NonReference => {}
            Marking::Idr { long, .. } => {
                self.pictures.retain(|p| p.pair == pair);
                self.max_long = long.then_some(0);
                current = self.max_long;
            }
            Marking::Sliding => self.sliding(id, pair)?,
            Marking::Adaptive(ops) => {
                for op in ops {
                    match *op {
                        Mmco::ForgetShort(diff) => {
                            let target = match self.short(id, current_num(id) - diff as i64) {
                                Ok(target) => target,
                                // 独立恢复图片清除主机旧 DPB；本地已清空的槽按已删除处理。
                                Err(_) if recovering => continue,
                                Err(error) => return Err(error),
                            };
                            self.remove(&target);
                        }
                        Mmco::ForgetLong(number) => {
                            let target = match self.long(id, number) {
                                Ok(target) => target,
                                Err(_) if recovering => continue,
                                Err(error) => return Err(error),
                            };
                            self.remove(&target);
                        }
                        Mmco::ToLong(diff, number) => {
                            self.check_long(number)?;
                            let target = self.short(id, current_num(id) - diff as i64)?;
                            for &index in &target.indices {
                                self.pictures[index].long = Some(number);
                            }
                            self.pictures
                                .retain(|p| p.long != Some(number) || p.pair == target.pair);
                        }
                        Mmco::Limit(plus_one) => {
                            self.max_long = plus_one.checked_sub(1);
                            self.pictures
                                .retain(|p| p.long.is_none() || p.long <= self.max_long);
                        }
                        Mmco::Reset => {
                            if reset {
                                return Err(invalid());
                            }
                            self.pictures.clear();
                            self.max_long = None;
                            reset = true;
                        }
                        Mmco::CurrentLong(number) => {
                            if current.is_some() {
                                return Err(invalid());
                            }
                            self.check_long(number)?;
                            self.pictures
                                .retain(|p| p.long != Some(number) || p.pair == pair);
                            current = Some(number);
                        }
                    }
                }
            }
        }
        if let Some(number) = current {
            self.check_long(number)?;
        }
        Ok((current, reset))
    }
    fn remove(&mut self, target: &Target) {
        let entries: Vec<_> = target
            .indices
            .iter()
            .map(|&i| (self.pictures[i].pair, self.pictures[i].bottom))
            .collect();
        self.pictures
            .retain(|p| !entries.contains(&(p.pair, p.bottom)));
    }
    fn check_long(&self, number: u32) -> Result<()> {
        if self.max_long.is_none_or(|max| number > max) {
            return Err(invalid());
        }
        Ok(())
    }
}
