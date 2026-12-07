#![allow(dead_code)]
//! 按 H.264 SPS/PPS/slice 字段独立构造逐行图片。
#[derive(Default)]
pub struct Writer(Vec<bool>);
impl Writer {
    pub fn bits(&mut self, value: u32, count: usize) {
        for bit in (0..count).rev() {
            self.0.push(value & (1 << bit) != 0);
        }
    }
    pub fn flag(&mut self, value: bool) {
        self.0.push(value);
    }
    pub fn ue(&mut self, value: u32) {
        let code = value as u64 + 1;
        let bits = 64 - code.leading_zeros() as usize;
        for _ in 1..bits {
            self.flag(false);
        }
        for bit in (0..bits).rev() {
            self.flag(code & (1 << bit) != 0);
        }
    }
    pub fn se(&mut self, value: i32) {
        self.ue(if value > 0 {
            value as u32 * 2 - 1
        } else {
            value.unsigned_abs() * 2
        });
    }
    pub fn nal(mut self, header: u8) -> Vec<u8> {
        self.flag(true);
        while self.0.len() % 8 != 0 {
            self.flag(false);
        }
        let mut out = vec![0, 0, 0, 1, header];
        let mut zeros = 0;
        for bits in self.0.chunks(8) {
            let mut byte = 0;
            for (i, bit) in bits.iter().enumerate() {
                byte |= u8::from(*bit) << (7 - i);
            }
            if zeros >= 2 && byte <= 3 {
                out.push(3);
                zeros = 0;
            }
            out.push(byte);
            zeros = if byte == 0 { zeros + 1 } else { 0 };
        }
        out
    }
}
#[derive(Clone)]
pub struct Sps {
    pub id: u32,
    pub poc_type: u32,
    pub refs: u32,
    pub frame_bits: usize,
    pub gaps: bool,
    pub progressive: bool,
    pub mbaff: bool,
    pub poc_bottom: i32,
}
impl Default for Sps {
    fn default() -> Self {
        Self {
            id: 0,
            poc_type: 0,
            refs: 4,
            frame_bits: 4,
            gaps: false,
            progressive: true,
            mbaff: false,
            poc_bottom: 0,
        }
    }
}
pub fn sps(s: &Sps) -> Vec<u8> {
    let mut w = Writer::default();
    w.bits(66, 8);
    w.bits(0, 8);
    w.bits(30, 8);
    w.ue(s.id);
    w.ue(s.frame_bits as u32 - 4);
    w.ue(s.poc_type);
    match s.poc_type {
        0 => w.ue(0),
        1 => {
            w.flag(false);
            w.se(-1);
            w.se(s.poc_bottom);
            w.ue(1);
            w.se(2);
        }
        _ => {}
    }
    w.ue(s.refs);
    w.flag(s.gaps);
    w.ue(3);
    w.ue(3);
    w.flag(s.progressive);
    if !s.progressive {
        w.flag(s.mbaff);
    }
    w.flag(true);
    w.flag(false);
    w.flag(false);
    w.nal(0x67)
}
#[derive(Clone)]
pub struct Pps {
    pub id: u32,
    pub sps: u32,
    pub active: [u32; 2],
    pub weighted: bool,
    pub bipred: u32,
    pub cabac: bool,
    pub bottom: bool,
    pub groups: Option<Groups>,
}
#[derive(Clone)]
pub enum Groups {
    Runs(Vec<u32>),
    Dispersed(u32),
    Rectangles(Vec<(u32, u32)>),
    Changing {
        kind: u32,
        direction: bool,
        rate: u32,
    },
    Explicit {
        count: u32,
        ids: Vec<u32>,
    },
}
impl Default for Pps {
    fn default() -> Self {
        Self {
            id: 0,
            sps: 0,
            active: [1, 1],
            weighted: false,
            bipred: 0,
            cabac: false,
            bottom: false,
            groups: None,
        }
    }
}
pub fn pps(p: &Pps) -> Vec<u8> {
    let mut w = Writer::default();
    w.ue(p.id);
    w.ue(p.sps);
    w.flag(p.cabac);
    w.flag(p.bottom);
    match &p.groups {
        None => w.ue(0),
        Some(Groups::Runs(runs)) => {
            w.ue(runs.len() as u32 - 1);
            w.ue(0);
            for &run in runs {
                w.ue(run - 1);
            }
        }
        Some(Groups::Dispersed(count)) => {
            w.ue(count - 1);
            w.ue(1);
        }
        Some(Groups::Rectangles(rects)) => {
            w.ue(rects.len() as u32);
            w.ue(2);
            for &(top, bottom) in rects {
                w.ue(top);
                w.ue(bottom);
            }
        }
        Some(Groups::Changing {
            kind,
            direction,
            rate,
        }) => {
            w.ue(1);
            w.ue(*kind);
            w.flag(*direction);
            w.ue(rate - 1);
        }
        Some(Groups::Explicit { count, ids }) => {
            w.ue(count - 1);
            w.ue(6);
            w.ue(ids.len() as u32 - 1);
            let bits = (32 - (count - 1).leading_zeros()) as usize;
            for &id in ids {
                w.bits(id, bits);
            }
        }
    }
    w.ue(p.active[0] - 1);
    w.ue(p.active[1] - 1);
    w.flag(p.weighted);
    w.bits(p.bipred, 2);
    w.se(0);
    w.se(0);
    w.se(0);
    w.flag(true);
    w.flag(false);
    w.flag(false);
    w.nal(0x68)
}
pub fn header(s: &Sps, p: &Pps) -> Vec<u8> {
    let mut h = sps(s);
    h.extend(pps(p));
    h
}
#[derive(Clone)]
pub struct Slice {
    pub frame: u32,
    pub poc: u32,
    pub kind: u32,
    pub reference: bool,
    pub idr: bool,
    pub idr_long: bool,
    pub first_mb: u32,
    pub pps: u32,
    pub active: Option<[u32; 2]>,
    pub lists: [Vec<(u32, u32)>; 2],
    pub mmco: Option<Vec<(u32, u32, u32)>>,
    pub delta: [i32; 2],
    pub field: Option<bool>,
    pub change_cycle: u32,
}
impl Slice {
    pub fn intra(frame: u32, poc: u32) -> Self {
        Self {
            frame,
            poc,
            kind: 2,
            reference: true,
            idr: false,
            idr_long: false,
            first_mb: 0,
            pps: 0,
            active: None,
            lists: Default::default(),
            mmco: None,
            delta: [0, 0],
            field: None,
            change_cycle: 0,
        }
    }
    pub fn idr() -> Self {
        Self {
            idr: true,
            ..Self::intra(0, 0)
        }
    }
    pub fn p(frame: u32, poc: u32) -> Self {
        Self {
            kind: 0,
            ..Self::intra(frame, poc)
        }
    }
    pub fn b(frame: u32, poc: u32) -> Self {
        Self {
            kind: 1,
            reference: false,
            ..Self::intra(frame, poc)
        }
    }
}
pub fn slice(sps: &Sps, pps: &Pps, s: &Slice) -> Vec<u8> {
    let mut w = Writer::default();
    w.ue(s.first_mb);
    w.ue(s.kind);
    w.ue(s.pps);
    w.bits(s.frame, sps.frame_bits);
    if !sps.progressive {
        w.flag(s.field.is_some());
        if let Some(bottom) = s.field {
            w.flag(bottom);
        }
    }
    if s.idr {
        w.ue(0);
    }
    match sps.poc_type {
        0 => {
            w.bits(s.poc, 4);
            if pps.bottom && s.field.is_none() {
                w.se(s.delta[1]);
            }
        }
        1 => {
            w.se(s.delta[0]);
            if pps.bottom && s.field.is_none() {
                w.se(s.delta[1]);
            }
        }
        _ => {}
    }
    if s.kind == 1 {
        w.flag(true);
    }
    let active = s.active.unwrap_or(pps.active);
    if s.kind != 2 {
        w.flag(s.active.is_some());
        if s.active.is_some() {
            w.ue(active[0] - 1);
            if s.kind == 1 {
                w.ue(active[1] - 1);
            }
        }
        for list in s.lists.iter().take(if s.kind == 1 { 2 } else { 1 }) {
            w.flag(!list.is_empty());
            for &(idc, value) in list {
                w.ue(idc);
                w.ue(value);
            }
            if !list.is_empty() {
                w.ue(3);
            }
        }
    }
    if (s.kind == 0 && pps.weighted) || (s.kind == 1 && pps.bipred == 1) {
        w.ue(0);
        w.ue(0);
        for count in active.iter().take(if s.kind == 1 { 2 } else { 1 }) {
            for _ in 0..*count {
                w.flag(true);
                w.se(1);
                w.se(0);
                w.flag(false);
            }
        }
    }
    if s.reference {
        if s.idr {
            w.flag(false);
            w.flag(s.idr_long);
        } else {
            w.flag(s.mmco.is_some());
            if let Some(ops) = &s.mmco {
                for &(op, a, b) in ops {
                    w.ue(op);
                    match op {
                        1 | 2 | 4 | 6 => w.ue(a),
                        3 => {
                            w.ue(a);
                            w.ue(b);
                        }
                        _ => {}
                    }
                }
                w.ue(0);
            }
        }
    }
    if pps.cabac && s.kind != 2 {
        w.ue(0);
    }
    w.se(0);
    w.ue(1);
    if let Some(Groups::Changing { rate, .. }) = &pps.groups {
        let max = 16u32.div_ceil(*rate);
        w.bits(s.change_cycle, (32 - max.leading_zeros()) as usize);
    }
    w.nal((if s.reference { 0x60 } else { 0 }) | if s.idr { 5 } else { 1 })
}
