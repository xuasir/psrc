use super::*;
impl History {
    pub(super) fn lists(&self, id: &Identity, lists: &Lists, poc: i64) -> Result<Vec<Target>> {
        if id.kind == 2 {
            return Ok(Vec::new());
        }
        let targets = self.targets(id, true);
        let mut short: Vec<_> = targets
            .iter()
            .filter(|t| t.long.is_none())
            .cloned()
            .collect();
        let mut long: Vec<_> = targets
            .iter()
            .filter(|t| t.long.is_some())
            .cloned()
            .collect();
        long.sort_by_key(|t| t.long);
        let mut defaults: [Vec<Target>; 2] = Default::default();
        if id.kind == 0 {
            short.sort_by_key(|t| {
                std::cmp::Reverse(if id.field.is_some() {
                    t.number.div_euclid(2)
                } else {
                    t.number
                })
            });
            defaults[0] = expand(&short, id.field);
            defaults[0].extend(expand(&long, id.field));
        } else {
            let entirely_modified = (0..2).all(|i| lists.modifications[i].len() == lists.active[i]);
            if short.iter().any(|t| t.picture_poc.is_none()) {
                if !entirely_modified {
                    return Err(invalid());
                }
            } else {
                let mut pairs = Vec::new();
                for t in &short {
                    if !pairs.contains(&t.pair) {
                        pairs.push(t.pair);
                    }
                }
                let orders: Vec<_> = pairs
                    .iter()
                    .map(|pair| {
                        short
                            .iter()
                            .find(|t| t.pair == *pair)
                            .unwrap()
                            .picture_poc
                            .unwrap()
                    })
                    .collect();
                if orders
                    .iter()
                    .enumerate()
                    .any(|(i, p)| orders[..i].contains(p))
                {
                    return Err(invalid());
                }
                if id.field.is_none() && orders.contains(&poc) {
                    return Err(invalid());
                }
                let mut past: Vec<_> = short
                    .iter()
                    .filter(|t| t.picture_poc.unwrap() <= poc)
                    .cloned()
                    .collect();
                let mut future: Vec<_> = short
                    .iter()
                    .filter(|t| t.picture_poc.unwrap() > poc)
                    .cloned()
                    .collect();
                past.sort_by_key(|t| std::cmp::Reverse(t.picture_poc));
                future.sort_by_key(|t| t.picture_poc);
                let mut first = past.clone();
                first.extend(future.clone());
                let mut second = future;
                second.extend(past);
                defaults[0] = expand(&first, id.field);
                defaults[1] = expand(&second, id.field);
                for list in &mut defaults {
                    list.extend(expand(&long, id.field));
                }
                if same(&defaults[0], &defaults[1]) && defaults[1].len() > 1 {
                    defaults[1].swap(0, 1);
                }
            }
        }
        let mut result = Vec::new();
        for (index, mut list) in
            defaults
                .into_iter()
                .enumerate()
                .take(if id.kind == 1 { 2 } else { 1 })
        {
            let active = lists.active[index];
            if lists.modifications[index].len() > active {
                return Err(invalid());
            }
            let modulus = (1i64 << id.sps.frame_bits) * if id.field.is_some() { 2 } else { 1 };
            let mut predicted = current_num(id);
            for (position, modification) in lists.modifications[index].iter().enumerate() {
                let target = match modification {
                    Modification::Long(number) => unique(targets.clone(), |t| {
                        t.long.is_some() && t.number == *number as i64
                    })?,
                    Modification::Sub(diff) | Modification::Add(diff) => {
                        let delta = if matches!(modification, Modification::Sub(_)) {
                            -(*diff as i64)
                        } else {
                            *diff as i64
                        };
                        predicted = (predicted + delta).rem_euclid(modulus);
                        let number = predicted
                            - if predicted > current_num(id) {
                                modulus
                            } else {
                                0
                            };
                        unique(targets.clone(), |t| t.long.is_none() && t.number == number)?
                    }
                };
                if position > list.len() {
                    return Err(invalid());
                }
                list.insert(position, target.clone());
                let mut cursor = position + 1;
                while cursor < list.len() {
                    if list[cursor].indices == target.indices {
                        list.remove(cursor);
                    } else {
                        cursor += 1;
                    }
                }
            }
            if list.len() < active {
                return Err(invalid());
            }
            result.extend(list.into_iter().take(active));
        }
        Ok(result)
    }
}
// 两个极性分别推进图片序列，交替输出同场和异场。
fn expand(targets: &[Target], field: Option<bool>) -> Vec<Target> {
    let Some(bottom) = field else {
        return targets.to_vec();
    };
    let mut groups = Vec::new();
    for target in targets {
        let key = (target.pair, target.long);
        if !groups.contains(&key) {
            groups.push(key);
        }
    }
    let mut cursors = [0, 0];
    let mut result = Vec::new();
    loop {
        let before = result.len();
        for (i, parity) in [bottom, !bottom].into_iter().enumerate() {
            while cursors[i] < groups.len() {
                let (pair, long) = groups[cursors[i]];
                cursors[i] += 1;
                if let Some(target) = targets
                    .iter()
                    .find(|t| t.pair == pair && t.long == long && t.bottom == Some(parity))
                {
                    result.push(target.clone());
                    break;
                }
            }
        }
        if result.len() == before {
            break;
        }
    }
    result
}
fn same(a: &[Target], b: &[Target]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.indices == b.indices)
}
