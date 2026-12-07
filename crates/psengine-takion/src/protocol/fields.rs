//! 有界 protobuf 基础字段；字段编号见 docs/protocol/senkusha.md。
use crate::{Result, TakionError, MAX_MESSAGE};
fn invalid() -> TakionError {
    TakionError::InvalidPacket("protobuf 字段")
}
#[derive(Clone, Copy)]
enum Value<'a> {
    Integer(u64),
    Bytes(&'a [u8]),
    Fixed64(u64),
    Fixed32,
}
pub(super) struct Fields<'a>(Vec<(u32, Value<'a>)>);
pub(super) fn varint(b: &[u8], pos: &mut usize) -> Result<u64> {
    let mut n = 0u64;
    for shift in (0..70).step_by(7) {
        let v = *b.get(*pos).ok_or_else(invalid)?;
        *pos += 1;
        if shift == 63 && v > 1 {
            return Err(invalid());
        }
        n |= ((v & 127) as u64) << shift;
        if v & 128 == 0 {
            return Ok(n);
        }
    }
    Err(invalid())
}
impl<'a> Fields<'a> {
    pub fn parse(b: &'a [u8]) -> Result<Self> {
        if b.len() > MAX_MESSAGE {
            return Err(invalid());
        }
        let mut fields = Vec::new();
        let mut pos = 0;
        while pos < b.len() {
            if fields.len() >= 1024 {
                return Err(invalid());
            }
            let key = varint(b, &mut pos)?;
            let number = key >> 3;
            if number == 0 || number > 0x1fff_ffff {
                return Err(invalid());
            }
            let value = match key & 7 {
                0 => Value::Integer(varint(b, &mut pos)?),
                1 => {
                    let s = b.get(pos..pos + 8).ok_or_else(invalid)?;
                    pos += 8;
                    Value::Fixed64(u64::from_le_bytes(s.try_into().unwrap()))
                }
                2 => {
                    let size = usize::try_from(varint(b, &mut pos)?).map_err(|_| invalid())?;
                    let end = pos.checked_add(size).ok_or_else(invalid)?;
                    let s = b.get(pos..end).ok_or_else(invalid)?;
                    pos = end;
                    Value::Bytes(s)
                }
                5 => {
                    b.get(pos..pos + 4).ok_or_else(invalid)?;
                    pos += 4;
                    Value::Fixed32
                }
                _ => return Err(invalid()),
            };
            fields.push((number as u32, value));
        }
        Ok(Self(fields))
    }
    fn get(&self, n: u32) -> Option<Value<'a>> {
        self.0.iter().rev().find(|f| f.0 == n).map(|f| f.1)
    }
    pub fn uint(&self, n: u32) -> Result<Option<u32>> {
        match self.get(n) {
            Some(Value::Integer(v)) => Ok(Some(u32::try_from(v).map_err(|_| invalid())?)),
            None => Ok(None),
            _ => Err(invalid()),
        }
    }
    pub fn required(&self, n: u32) -> Result<u32> {
        self.uint(n)?.ok_or_else(invalid)
    }
    pub fn signed(&self, n: u32) -> Result<Option<i32>> {
        match self.get(n) {
            Some(Value::Integer(v)) => Ok(Some(v as i32)),
            None => Ok(None),
            _ => Err(invalid()),
        }
    }
    pub fn boolean(&self, n: u32) -> Result<Option<bool>> {
        match self.get(n) {
            Some(Value::Integer(v)) => Ok(Some(v != 0)),
            None => Ok(None),
            _ => Err(invalid()),
        }
    }
    pub fn required_bool(&self, n: u32) -> Result<bool> {
        self.boolean(n)?.ok_or_else(invalid)
    }
    pub fn bytes(&self, n: u32) -> Result<Option<&'a [u8]>> {
        match self.get(n) {
            Some(Value::Bytes(b)) => Ok(Some(b)),
            None => Ok(None),
            _ => Err(invalid()),
        }
    }
    pub fn required_bytes(&self, n: u32) -> Result<&'a [u8]> {
        self.bytes(n)?.ok_or_else(invalid)
    }
    pub fn string(&self, n: u32) -> Result<Option<String>> {
        self.bytes(n)?
            .map(|b| {
                std::str::from_utf8(b)
                    .map(str::to_owned)
                    .map_err(|_| invalid())
            })
            .transpose()
    }
    pub fn required_string(&self, n: u32) -> Result<String> {
        self.string(n)?.ok_or_else(invalid)
    }
    pub fn double(&self, n: u32) -> Result<Option<f64>> {
        match self.get(n) {
            Some(Value::Fixed64(v)) => {
                let v = f64::from_bits(v);
                if !v.is_finite() {
                    return Err(invalid());
                }
                Ok(Some(v))
            }
            None => Ok(None),
            _ => Err(invalid()),
        }
    }
    pub fn repeated(&self, n: u32, limit: usize) -> Result<Vec<&'a [u8]>> {
        let mut out = Vec::new();
        for (id, v) in &self.0 {
            if *id == n {
                if out.len() >= limit {
                    return Err(invalid());
                }
                if let Value::Bytes(b) = v {
                    out.push(*b);
                } else {
                    return Err(invalid());
                }
            }
        }
        Ok(out)
    }
    pub fn integers(&self, n: u32, limit: usize) -> Result<Vec<u32>> {
        let mut out = Vec::new();
        for (id, v) in &self.0 {
            if *id != n {
                continue;
            }
            match v {
                Value::Integer(v) => out.push(u32::try_from(*v).map_err(|_| invalid())?),
                Value::Bytes(b) => {
                    let mut pos = 0;
                    while pos < b.len() {
                        out.push(u32::try_from(varint(b, &mut pos)?).map_err(|_| invalid())?);
                        if out.len() > limit {
                            return Err(invalid());
                        }
                    }
                }
                _ => return Err(invalid()),
            }
            if out.len() > limit {
                return Err(invalid());
            }
        }
        Ok(out)
    }
}
#[derive(Default)]
pub(super) struct Encoder(Vec<u8>);
impl Encoder {
    fn integer_raw(&mut self, mut v: u64) {
        while v >= 128 {
            self.0.push((v as u8) | 128);
            v >>= 7;
        }
        self.0.push(v as u8);
    }
    pub fn uint(&mut self, n: u32, v: u32) {
        self.integer_raw((n as u64) << 3);
        self.integer_raw(v as u64);
    }
    pub fn signed(&mut self, n: u32, v: i32) {
        self.integer_raw((n as u64) << 3);
        self.integer_raw(v as i64 as u64);
    }
    pub fn boolean(&mut self, n: u32, v: bool) {
        self.uint(n, u32::from(v));
    }
    pub fn bytes(&mut self, n: u32, v: &[u8]) {
        self.integer_raw(((n as u64) << 3) | 2);
        self.integer_raw(v.len() as u64);
        self.0.extend(v);
    }
    pub fn string(&mut self, n: u32, v: &str) {
        self.bytes(n, v.as_bytes());
    }
    pub fn opt_uint(&mut self, n: u32, v: Option<u32>) {
        if let Some(v) = v {
            self.uint(n, v);
        }
    }
    pub fn opt_bool(&mut self, n: u32, v: Option<bool>) {
        if let Some(v) = v {
            self.boolean(n, v);
        }
    }
    pub fn opt_bytes(&mut self, n: u32, v: Option<&[u8]>) {
        if let Some(v) = v {
            self.bytes(n, v);
        }
    }
    pub fn opt_string(&mut self, n: u32, v: Option<&str>) {
        if let Some(v) = v {
            self.string(n, v);
        }
    }
    pub fn double(&mut self, n: u32, v: f64) -> Result<()> {
        if !v.is_finite() {
            return Err(invalid());
        }
        self.integer_raw(((n as u64) << 3) | 1);
        self.0.extend(v.to_le_bytes());
        Ok(())
    }
    pub fn finish(self) -> Result<Vec<u8>> {
        if self.0.len() > MAX_MESSAGE {
            return Err(invalid());
        }
        Ok(self.0)
    }
}
