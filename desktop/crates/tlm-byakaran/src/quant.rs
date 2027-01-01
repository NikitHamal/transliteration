//! Quantization formats and direct quantized math kernels for Byakaran v0.1 `.byk4` tensors.
//!
//! Supported formats (row-major flat, padded to block multiple if needed):
//! - `q4_b128`: block=128, 66 bytes/block (`f16` LE scale + 64 packed nibble bytes)
//! - `q8_0`:    block=32,  34 bytes/block (`f16` LE scale + 32 signed `i8` values)
//! - `fp16`:    block=1,   2 bytes/elem (`f16` LE)

use serde::{Deserialize, Serialize};

/// Block size (in elements) for `q4_b128`.
pub const Q4_B128_BLOCK_SIZE: usize = 128;
/// Byte size per block for `q4_b128` (2-byte f16 scale + 64 packed bytes).
pub const Q4_B128_BLOCK_BYTES: usize = 66;

/// Block size (in elements) for `q8_0`.
pub const Q8_0_BLOCK_SIZE: usize = 32;
/// Byte size per block for `q8_0` (2-byte f16 scale + 32 i8 values).
pub const Q8_0_BLOCK_BYTES: usize = 34;

/// Tensor storage dtype in `.byk4` v1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DType {
    #[serde(rename = "q4_b128")]
    Q4B128,
    #[serde(rename = "q8_0")]
    Q8_0,
    #[serde(rename = "fp16")]
    Fp16,
}

impl DType {
    pub const fn block_size(self) -> usize {
        match self {
            DType::Q4B128 => Q4_B128_BLOCK_SIZE,
            DType::Q8_0 => Q8_0_BLOCK_SIZE,
            DType::Fp16 => 1,
        }
    }

    pub const fn block_bytes(self) -> usize {
        match self {
            DType::Q4B128 => Q4_B128_BLOCK_BYTES,
            DType::Q8_0 => Q8_0_BLOCK_BYTES,
            DType::Fp16 => 2,
        }
    }

    /// Expected byte length for `n_elems` elements (padded up to a block multiple).
    pub const fn expected_nbytes(self, n_elems: usize) -> usize {
        let bs = self.block_size();
        let n_blocks = n_elems.div_ceil(bs);
        n_blocks * self.block_bytes()
    }
}

/// Convert IEEE-754 binary16 (`u16`) to `f32` in pure Rust.
#[inline]
pub fn f16_to_f32(bits: u16) -> f32 {
    let sign = ((bits as u32) & 0x8000) << 16;
    let exp = ((bits >> 10) & 0x1F) as u32;
    let frac = (bits & 0x03FF) as u32;

    let f32_bits = if exp == 0 {
        if frac == 0 {
            sign
        } else {
            // Subnormal binary16 -> normalized f32
            let mut m = frac;
            let mut e: i32 = -14;
            while (m & 0x0400) == 0 {
                m <<= 1;
                e -= 1;
            }
            m &= 0x03FF;
            let exp32 = ((e + 127) as u32) << 23;
            sign | exp32 | (m << 13)
        }
    } else if exp == 0x1F {
        // Inf or NaN
        sign | 0x7F80_0000 | (frac << 13)
    } else {
        let exp32 = (exp + 112) << 23;
        sign | exp32 | (frac << 13)
    };
    f32::from_bits(f32_bits)
}

/// Convert `f32` to IEEE-754 binary16 (`u16`) with round-to-nearest-even (used in tests/builders).
pub fn f32_to_f16(val: f32) -> u16 {
    let bits = val.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32;
    let frac = bits & 0x007F_FFFF;

    if exp == 0xFF {
        // Inf or NaN
        if frac == 0 {
            return sign | 0x7C00;
        }
        let nan_frac = ((frac >> 13) as u16).max(1);
        return sign | 0x7C00 | nan_frac;
    }

    let unbiased = exp - 127;
    if unbiased > 15 {
        // Overflow -> Inf
        return sign | 0x7C00;
    }
    if unbiased < -24 {
        // Underflow -> zero
        return sign;
    }
    if unbiased < -14 {
        // Subnormal binary16
        let mant = frac | 0x0080_0000;
        let shift = (-14 - unbiased) as u32 + 13;
        let rounded = (mant + (1u32 << (shift - 1))) >> shift;
        return sign | (rounded as u16);
    }

    let exp16 = ((unbiased + 15) as u16) << 10;
    // Round to nearest even
    let round_bit = 1u32 << 12;
    let lsb = (frac >> 13) & 1;
    let rem = frac & 0x1FFF;
    let mut frac16 = (frac >> 13) as u16;
    if rem > round_bit || (rem == round_bit && lsb == 1) {
        frac16 += 1;
        if frac16 == 0x0400 {
            return sign | (exp16 + 0x0400);
        }
    }
    sign | exp16 | frac16
}

#[inline]
fn read_f16_le(bytes: &[u8], off: usize) -> f32 {
    f16_to_f32(u16::from_le_bytes([bytes[off], bytes[off + 1]]))
}

/// Dequantize a flat `fp16` tensor slice of `n_elems` elements into `f32`.
pub fn dequant_fp16(data: &[u8], n_elems: usize) -> Vec<f32> {
    debug_assert!(data.len() >= n_elems * 2);
    let mut out = Vec::with_capacity(n_elems);
    for i in 0..n_elems {
        out.push(read_f16_le(data, i * 2));
    }
    out
}

/// Dequantize a flat `q8_0` tensor slice of `n_elems` elements into `f32`.
pub fn dequant_q8_0(data: &[u8], n_elems: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(n_elems);
    let mut off = 0usize;
    let mut remaining = n_elems;
    while remaining > 0 {
        let scale = read_f16_le(data, off);
        let qs = &data[off + 2..off + Q8_0_BLOCK_BYTES];
        let take = remaining.min(Q8_0_BLOCK_SIZE);
        for &q in &qs[..take] {
            out.push((q as i8 as f32) * scale);
        }
        off += Q8_0_BLOCK_BYTES;
        remaining -= take;
    }
    out
}

/// Dequantize a flat `q4_b128` tensor slice of `n_elems` elements into `f32`.
pub fn dequant_q4_b128(data: &[u8], n_elems: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(n_elems);
    let mut off = 0usize;
    let mut remaining = n_elems;
    while remaining > 0 {
        let scale = read_f16_le(data, off);
        let packed = &data[off + 2..off + Q4_B128_BLOCK_BYTES];
        let take = remaining.min(Q4_B128_BLOCK_SIZE);
        let mut produced = 0usize;
        for &b in packed {
            if produced >= take {
                break;
            }
            let lo = ((b & 0x0F) as i32 - 8) as f32 * scale;
            out.push(lo);
            produced += 1;
            if produced >= take {
                break;
            }
            let hi = (((b >> 4) & 0x0F) as i32 - 8) as f32 * scale;
            out.push(hi);
            produced += 1;
        }
        off += Q4_B128_BLOCK_BYTES;
        remaining -= take;
    }
    out
}

/// Dequantize any supported dtype into a `Vec<f32>` of length `n_elems`.
pub fn dequant_tensor(data: &[u8], dtype: DType, n_elems: usize) -> Vec<f32> {
    match dtype {
        DType::Fp16 => dequant_fp16(data, n_elems),
        DType::Q8_0 => dequant_q8_0(data, n_elems),
        DType::Q4B128 => dequant_q4_b128(data, n_elems),
    }
}

/// Dot product of one `q4_b128` row (`cols` must be a multiple of 128) with `x: &[f32]`.
#[inline]
fn dot_q4_b128_aligned(row_bytes: &[u8], x: &[f32]) -> f32 {
    let n_blocks = x.len() / Q4_B128_BLOCK_SIZE;
    let mut sum = 0.0f32;
    for b_idx in 0..n_blocks {
        let blk = &row_bytes[b_idx * Q4_B128_BLOCK_BYTES..(b_idx + 1) * Q4_B128_BLOCK_BYTES];
        let scale = read_f16_le(blk, 0);
        let packed = &blk[2..66];
        let xb = &x[b_idx * Q4_B128_BLOCK_SIZE..(b_idx + 1) * Q4_B128_BLOCK_SIZE];
        let mut acc = 0.0f32;
        for j in 0..64 {
            let byte = packed[j];
            let lo = ((byte & 0x0F) as i32 - 8) as f32;
            let hi = (((byte >> 4) & 0x0F) as i32 - 8) as f32;
            acc += lo * xb[2 * j] + hi * xb[2 * j + 1];
        }
        sum += acc * scale;
    }
    sum
}

/// Dot product of one `q8_0` row (`cols` must be a multiple of 32) with `x: &[f32]`.
#[inline]
fn dot_q8_0_aligned(row_bytes: &[u8], x: &[f32]) -> f32 {
    let n_blocks = x.len() / Q8_0_BLOCK_SIZE;
    let mut sum = 0.0f32;
    for b_idx in 0..n_blocks {
        let blk = &row_bytes[b_idx * Q8_0_BLOCK_BYTES..(b_idx + 1) * Q8_0_BLOCK_BYTES];
        let scale = read_f16_le(blk, 0);
        let qs = &blk[2..34];
        let xb = &x[b_idx * Q8_0_BLOCK_SIZE..(b_idx + 1) * Q8_0_BLOCK_SIZE];
        let mut acc = 0.0f32;
        for j in 0..32 {
            acc += (qs[j] as i8 as f32) * xb[j];
        }
        sum += acc * scale;
    }
    sum
}

/// Matrix-vector product `out[r] = dot(W[r, :], x)` for `W` of shape `[rows, cols]`
/// stored in `q4_b128`, `q8_0`, or `fp16` (row-major flat).
///
/// Uses direct block-wise dot products without allocating when `cols` is a multiple of
/// `dtype.block_size()` (true for all Byakaran v0.1 production matrices).
pub fn matvec(
    w_data: &[u8],
    dtype: DType,
    rows: usize,
    cols: usize,
    x: &[f32],
    out: &mut [f32],
) {
    debug_assert_eq!(x.len(), cols);
    debug_assert_eq!(out.len(), rows);

    match dtype {
        DType::Q4B128 => {
            if cols.is_multiple_of(Q4_B128_BLOCK_SIZE) {
                let row_bytes = (cols / Q4_B128_BLOCK_SIZE) * Q4_B128_BLOCK_BYTES;
                for (r, slot) in out.iter_mut().enumerate() {
                    let row = &w_data[r * row_bytes..(r + 1) * row_bytes];
                    *slot = dot_q4_b128_aligned(row, x);
                }
            } else {
                // General row-major flat fallback for tiny/unaligned test tensors.
                for (r, slot) in out.iter_mut().enumerate() {
                    let base = r * cols;
                    let mut sum = 0.0f32;
                    for (c, &xv) in x.iter().enumerate() {
                        let idx = base + c;
                        let blk = idx / Q4_B128_BLOCK_SIZE;
                        let lane = idx % Q4_B128_BLOCK_SIZE;
                        let blk_off = blk * Q4_B128_BLOCK_BYTES;
                        let scale = read_f16_le(w_data, blk_off);
                        let byte = w_data[blk_off + 2 + (lane / 2)];
                        let nib = if (lane & 1) == 0 {
                            byte & 0x0F
                        } else {
                            (byte >> 4) & 0x0F
                        };
                        sum += ((nib as i32 - 8) as f32 * scale) * xv;
                    }
                    *slot = sum;
                }
            }
        }
        DType::Q8_0 => {
            if cols.is_multiple_of(Q8_0_BLOCK_SIZE) {
                let row_bytes = (cols / Q8_0_BLOCK_SIZE) * Q8_0_BLOCK_BYTES;
                for (r, slot) in out.iter_mut().enumerate() {
                    let row = &w_data[r * row_bytes..(r + 1) * row_bytes];
                    *slot = dot_q8_0_aligned(row, x);
                }
            } else {
                for (r, slot) in out.iter_mut().enumerate() {
                    let base = r * cols;
                    let mut sum = 0.0f32;
                    for (c, &xv) in x.iter().enumerate() {
                        let idx = base + c;
                        let blk = idx / Q8_0_BLOCK_SIZE;
                        let lane = idx % Q8_0_BLOCK_SIZE;
                        let blk_off = blk * Q8_0_BLOCK_BYTES;
                        let scale = read_f16_le(w_data, blk_off);
                        let q = w_data[blk_off + 2 + lane] as i8 as f32;
                        sum += (q * scale) * xv;
                    }
                    *slot = sum;
                }
            }
        }
        DType::Fp16 => {
            let row_bytes = cols * 2;
            for (r, slot) in out.iter_mut().enumerate() {
                let row = &w_data[r * row_bytes..(r + 1) * row_bytes];
                let mut sum = 0.0f32;
                for (c, &xv) in x.iter().enumerate() {
                    sum += read_f16_le(row, c * 2) * xv;
                }
                *slot = sum;
            }
        }
    }
}

/// Extract a single embedding row `row_idx` of length `cols` into `out` without dequantizing
/// the full table.
pub fn embed_row(
    w_data: &[u8],
    dtype: DType,
    row_idx: usize,
    cols: usize,
    out: &mut [f32],
) {
    debug_assert_eq!(out.len(), cols);
    match dtype {
        DType::Q8_0 => {
            if cols.is_multiple_of(Q8_0_BLOCK_SIZE) {
                let n_blocks = cols / Q8_0_BLOCK_SIZE;
                let row_bytes = n_blocks * Q8_0_BLOCK_BYTES;
                let row = &w_data[row_idx * row_bytes..(row_idx + 1) * row_bytes];
                for b_idx in 0..n_blocks {
                    let blk = &row[b_idx * Q8_0_BLOCK_BYTES..(b_idx + 1) * Q8_0_BLOCK_BYTES];
                    let scale = read_f16_le(blk, 0);
                    let qs = &blk[2..34];
                    let dst = &mut out[b_idx * Q8_0_BLOCK_SIZE..(b_idx + 1) * Q8_0_BLOCK_SIZE];
                    for j in 0..32 {
                        dst[j] = (qs[j] as i8 as f32) * scale;
                    }
                }
            } else {
                let base = row_idx * cols;
                for (c, slot) in out.iter_mut().enumerate() {
                    let idx = base + c;
                    let blk = idx / Q8_0_BLOCK_SIZE;
                    let lane = idx % Q8_0_BLOCK_SIZE;
                    let blk_off = blk * Q8_0_BLOCK_BYTES;
                    let scale = read_f16_le(w_data, blk_off);
                    *slot = (w_data[blk_off + 2 + lane] as i8 as f32) * scale;
                }
            }
        }
        DType::Q4B128 => {
            if cols.is_multiple_of(Q4_B128_BLOCK_SIZE) {
                let n_blocks = cols / Q4_B128_BLOCK_SIZE;
                let row_bytes = n_blocks * Q4_B128_BLOCK_BYTES;
                let row = &w_data[row_idx * row_bytes..(row_idx + 1) * row_bytes];
                for b_idx in 0..n_blocks {
                    let blk = &row[b_idx * Q4_B128_BLOCK_BYTES..(b_idx + 1) * Q4_B128_BLOCK_BYTES];
                    let scale = read_f16_le(blk, 0);
                    let packed = &blk[2..66];
                    let dst = &mut out[b_idx * Q4_B128_BLOCK_SIZE..(b_idx + 1) * Q4_B128_BLOCK_SIZE];
                    for j in 0..64 {
                        let byte = packed[j];
                        dst[2 * j] = ((byte & 0x0F) as i32 - 8) as f32 * scale;
                        dst[2 * j + 1] = (((byte >> 4) & 0x0F) as i32 - 8) as f32 * scale;
                    }
                }
            } else {
                let base = row_idx * cols;
                for (c, slot) in out.iter_mut().enumerate() {
                    let idx = base + c;
                    let blk = idx / Q4_B128_BLOCK_SIZE;
                    let lane = idx % Q4_B128_BLOCK_SIZE;
                    let blk_off = blk * Q4_B128_BLOCK_BYTES;
                    let scale = read_f16_le(w_data, blk_off);
                    let byte = w_data[blk_off + 2 + (lane / 2)];
                    let nib = if (lane & 1) == 0 {
                        byte & 0x0F
                    } else {
                        (byte >> 4) & 0x0F
                    };
                    *slot = ((nib as i32 - 8) as f32) * scale;
                }
            }
        }
        DType::Fp16 => {
            let off = row_idx * cols * 2;
            for (c, slot) in out.iter_mut().enumerate() {
                *slot = read_f16_le(w_data, off + c * 2);
            }
        }
    }
}

/// Quantize a flat `f32` slice into `fp16` bytes (little-endian).
pub fn quantize_fp16(values: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 2);
    for &v in values {
        out.extend_from_slice(&f32_to_f16(v).to_le_bytes());
    }
    out
}

/// Quantize a flat `f32` slice into `q8_0` bytes (padded to multiple of 32).
pub fn quantize_q8_0(values: &[f32]) -> Vec<u8> {
    let n_blocks = values.len().div_ceil(Q8_0_BLOCK_SIZE);
    let mut out = Vec::with_capacity(n_blocks * Q8_0_BLOCK_BYTES);
    for b in 0..n_blocks {
        let start = b * Q8_0_BLOCK_SIZE;
        let end = (start + Q8_0_BLOCK_SIZE).min(values.len());
        let slice = &values[start..end];
        let max_abs = slice.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
        let scale = if max_abs > 0.0 { max_abs / 127.0 } else { 0.0 };
        let scale_f16 = f32_to_f16(scale);
        let eff_scale = f16_to_f32(scale_f16);
        out.extend_from_slice(&scale_f16.to_le_bytes());
        for j in 0..Q8_0_BLOCK_SIZE {
            let v = if start + j < values.len() { values[start + j] } else { 0.0 };
            let q = if eff_scale > 0.0 {
                (v / eff_scale).round().clamp(-127.0, 127.0) as i8
            } else {
                0i8
            };
            out.push(q as u8);
        }
    }
    out
}

/// Quantize a flat `f32` slice into `q4_b128` bytes (padded to multiple of 128).
pub fn quantize_q4_b128(values: &[f32]) -> Vec<u8> {
    let n_blocks = values.len().div_ceil(Q4_B128_BLOCK_SIZE);
    let mut out = Vec::with_capacity(n_blocks * Q4_B128_BLOCK_BYTES);
    for b in 0..n_blocks {
        let start = b * Q4_B128_BLOCK_SIZE;
        let end = (start + Q4_B128_BLOCK_SIZE).min(values.len());
        let slice = &values[start..end];
        let max_abs = slice.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
        let scale = if max_abs > 0.0 { max_abs / 7.0 } else { 0.0 };
        let scale_f16 = f32_to_f16(scale);
        let eff_scale = f16_to_f32(scale_f16);
        out.extend_from_slice(&scale_f16.to_le_bytes());
        for j in 0..64 {
            let v0 = if start + 2 * j < values.len() { values[start + 2 * j] } else { 0.0 };
            let v1 = if start + 2 * j + 1 < values.len() { values[start + 2 * j + 1] } else { 0.0 };
            let q0 = if eff_scale > 0.0 {
                ((v0 / eff_scale).round().clamp(-8.0, 7.0) as i32 + 8) as u8
            } else {
                8u8
            };
            let q1 = if eff_scale > 0.0 {
                ((v1 / eff_scale).round().clamp(-8.0, 7.0) as i32 + 8) as u8
            } else {
                8u8
            };
            out.push((q0 & 0x0F) | ((q1 & 0x0F) << 4));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f16_roundtrip_special_and_normal() {
        assert_eq!(f16_to_f32(0x0000), 0.0);
        assert!(f16_to_f32(0x8000).is_sign_negative() && f16_to_f32(0x8000) == 0.0);
        assert!(f16_to_f32(0x7C00).is_infinite() && f16_to_f32(0x7C00).is_sign_positive());
        assert!(f16_to_f32(0xFC00).is_infinite() && f16_to_f32(0xFC00).is_sign_negative());
        assert!(f16_to_f32(0x7E00).is_nan());
        // Subnormal: smallest positive f16 = 2^-24
        let smallest = f16_to_f32(0x0001);
        assert!((smallest - 2.0f32.powi(-24)).abs() < 1e-12);
        for &v in &[1.0f32, -1.0, 0.5, 0.125, 3.5, -12.25, 65504.0, 1e-4] {
            let h = f32_to_f16(v);
            let back = f16_to_f32(h);
            assert!((back - v).abs() <= v.abs() * 1e-3 + 1e-6, "v={v} back={back}");
        }
    }

    #[test]
    fn q4_b128_dequant_and_matvec_parity() {
        // Test both aligned (cols=256) and unaligned (cols=19)
        for &(rows, cols) in &[(4usize, 256usize), (5, 19)] {
            let w: Vec<f32> = (0..rows * cols)
                .map(|i| ((i as f32 * 0.37).sin()) * 0.8)
                .collect();
            let q = quantize_q4_b128(&w);
            let deq = dequant_q4_b128(&q, rows * cols);
            let x: Vec<f32> = (0..cols).map(|i| (i as f32 * 0.19).cos()).collect();

            let mut mv = vec![0.0f32; rows];
            matvec(&q, DType::Q4B128, rows, cols, &x, &mut mv);

            for r in 0..rows {
                let ref_dot: f32 = (0..cols).map(|c| deq[r * cols + c] * x[c]).sum();
                assert!(
                    (mv[r] - ref_dot).abs() < 1e-4,
                    "q4_b128 mismatch rows={rows} cols={cols} r={r}: got={} ref={ref_dot}",
                    mv[r]
                );
            }
        }
    }

    #[test]
    fn q8_0_dequant_and_matvec_parity() {
        for &(rows, cols) in &[(6usize, 96usize), (5, 19)] {
            let w: Vec<f32> = (0..rows * cols)
                .map(|i| ((i as f32 * 0.23).cos()) * 1.5)
                .collect();
            let q = quantize_q8_0(&w);
            let deq = dequant_q8_0(&q, rows * cols);
            let x: Vec<f32> = (0..cols).map(|i| (i as f32 * 0.31).sin()).collect();

            let mut mv = vec![0.0f32; rows];
            matvec(&q, DType::Q8_0, rows, cols, &x, &mut mv);

            for r in 0..rows {
                let ref_dot: f32 = (0..cols).map(|c| deq[r * cols + c] * x[c]).sum();
                assert!(
                    (mv[r] - ref_dot).abs() < 1e-4,
                    "q8_0 mismatch rows={rows} cols={cols} r={r}: got={} ref={ref_dot}",
                    mv[r]
                );
                let mut row_out = vec![0.0f32; cols];
                embed_row(&q, DType::Q8_0, r, cols, &mut row_out);
                for c in 0..cols {
                    assert!((row_out[c] - deq[r * cols + c]).abs() < 1e-6);
                }
            }
        }
    }

    #[test]
    fn fp16_dequant_and_matvec_parity() {
        let rows = 3;
        let cols = 17;
        let w: Vec<f32> = (0..rows * cols).map(|i| (i as f32 - 20.0) * 0.1).collect();
        let q = quantize_fp16(&w);
        let deq = dequant_fp16(&q, rows * cols);
        let x: Vec<f32> = (0..cols).map(|i| (i as f32) * 0.05).collect();
        let mut mv = vec![0.0f32; rows];
        matvec(&q, DType::Fp16, rows, cols, &x, &mut mv);
        for r in 0..rows {
            let ref_dot: f32 = (0..cols).map(|c| deq[r * cols + c] * x[c]).sum();
            assert!((mv[r] - ref_dot).abs() < 1e-5);
        }
    }
}
