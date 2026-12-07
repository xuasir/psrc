//! GF(256) 系统 Cauchy 码；仅消元缺失源列，依据 video.md 的数学规格。
use crate::{Result, StreamError};
const fn tables() -> ([u8; 512], [u8; 256]) {
    let mut exp = [0; 512];
    let mut log = [0; 256];
    let mut x = 1u16;
    let mut i = 0;
    while i < 255 {
        exp[i] = x as u8;
        log[x as usize] = i as u8;
        x <<= 1;
        if x & 256 != 0 {
            x ^= 0x11d;
        }
        i += 1;
    }
    while i < 512 {
        exp[i] = exp[i - 255];
        i += 1;
    }
    (exp, log)
}
const TABLES: ([u8; 512], [u8; 256]) = tables();
pub fn multiply(a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 {
        0
    } else {
        TABLES.0[TABLES.1[a as usize] as usize + TABLES.1[b as usize] as usize]
    }
}
fn inverse(a: u8) -> Result<u8> {
    if a == 0 {
        Err(StreamError::Singular)
    } else {
        Ok(TABLES.0[255 - TABLES.1[a as usize] as usize])
    }
}
fn coefficient(row: usize, col: usize, parity: usize) -> u8 {
    inverse((row ^ (parity + col)) as u8).expect("disjoint Cauchy domains")
}
fn layout(source: usize, parity: usize, size: usize) -> Result<()> {
    if source == 0 || parity == 0 || source + parity > 256 || size == 0 || size > 65535 {
        return Err(StreamError::Invalid("FEC 布局"));
    }
    Ok(())
}
fn axpy(out: &mut [u8], input: &[u8], c: u8) {
    if c != 0 {
        for (o, &v) in out.iter_mut().zip(input) {
            *o ^= multiply(c, v);
        }
    }
}
pub fn encode(source: &[Vec<u8>], parity: usize) -> Result<Vec<Vec<u8>>> {
    let size = source.first().map_or(0, Vec::len);
    layout(source.len(), parity, size)?;
    if source.iter().any(|v| v.len() != size) {
        return Err(StreamError::Invalid("FEC 码字尺寸"));
    }
    let mut out = vec![vec![0; size]; parity];
    for (r, row) in out.iter_mut().enumerate() {
        for (c, data) in source.iter().enumerate() {
            axpy(row, data, coefficient(r, c, parity));
        }
    }
    Ok(out)
}
/// 提交前完成全部恢复与校验，错误保持调用者已有分片。
pub fn recover(shards: &mut [Option<Vec<u8>>], source: usize, max_work: usize) -> Result<usize> {
    if source >= shards.len() {
        return Err(StreamError::Invalid("FEC 源数量"));
    }
    let parity = shards.len() - source;
    let size = shards.iter().flatten().next().map_or(0, Vec::len);
    layout(source, parity, size)?;
    if shards.iter().flatten().any(|s| s.len() != size) {
        return Err(StreamError::Invalid("FEC 码字尺寸"));
    }
    let missing: Vec<_> = (0..source).filter(|&i| shards[i].is_none()).collect();
    let n = missing.len();
    if n == 0 {
        return Ok(0);
    }
    let rows: Vec<_> = (source..shards.len())
        .filter(|&i| shards[i].is_some())
        .take(n)
        .collect();
    if rows.len() != n {
        return Err(StreamError::Insufficient);
    }
    let work = n
        .saturating_mul(source + n)
        .saturating_mul(size)
        .saturating_add(n.saturating_pow(3));
    if work > max_work {
        return Err(StreamError::Budget("FEC 运算"));
    }
    let mut matrix = vec![vec![0; n * 2]; n];
    let mut rhs = Vec::with_capacity(n);
    for (r, &index) in rows.iter().enumerate() {
        for (c, &col) in missing.iter().enumerate() {
            matrix[r][c] = coefficient(index - source, col, parity);
        }
        matrix[r][n + r] = 1;
        let mut data = shards[index].as_ref().unwrap().clone();
        for (c, data_source) in shards[..source].iter().enumerate() {
            if let Some(s) = data_source {
                axpy(&mut data, s, coefficient(index - source, c, parity));
            }
        }
        rhs.push(data);
    }
    for col in 0..n {
        let pivot = (col..n)
            .find(|&r| matrix[r][col] != 0)
            .ok_or(StreamError::Singular)?;
        matrix.swap(col, pivot);
        let scale = inverse(matrix[col][col])?;
        for v in &mut matrix[col] {
            *v = multiply(*v, scale);
        }
        let pivot_row = matrix[col].clone();
        for (r, row) in matrix.iter_mut().enumerate() {
            if r != col {
                let c = row[col];
                axpy(row, &pivot_row, c);
            }
        }
    }
    let mut recovered = Vec::with_capacity(n);
    for row in &matrix {
        let mut data = vec![0; size];
        for (c, s) in rhs.iter().enumerate() {
            axpy(&mut data, s, row[n + c]);
        }
        recovered.push(data);
    }
    for (i, data) in missing.into_iter().zip(recovered) {
        shards[i] = Some(data);
    }
    Ok(n)
}
