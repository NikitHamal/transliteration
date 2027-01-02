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

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn hsum256_ps(v: std::arch::x86_64::__m256) -> f32 {
    use std::arch::x86_64::*;
    let lo = _mm256_castps256_ps128(v);
    let hi = _mm256_extractf128_ps(v, 1);
    let sum128 = _mm_add_ps(lo, hi);
    let shuf = _mm_movehdup_ps(sum128);
    let sums = _mm_add_ps(sum128, shuf);
    let shuf2 = _mm_movehl_ps(sums, sums);
    _mm_cvtss_f32(_mm_add_ss(sums, shuf2))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn dot_q4_b128_aligned_avx2(row_bytes: &[u8], x: &[f32]) -> f32 {
    use std::arch::x86_64::*;
    let n_blocks = x.len() / Q4_B128_BLOCK_SIZE;
    let mask_lo = _mm_set1_epi8(0x0F);
    let bias8 = _mm_set1_epi8(8);
    let mut sum = 0.0f32;
    let x_ptr = x.as_ptr();
    let r_ptr = row_bytes.as_ptr();

    for b_idx in 0..n_blocks {
        let blk_ptr = r_ptr.add(b_idx * Q4_B128_BLOCK_BYTES);
        let scale_bits = u16::from_le_bytes([*blk_ptr, *blk_ptr.add(1)]);
        let scale = f16_to_f32(scale_bits);
        let p_ptr = blk_ptr.add(2);
        let xb_ptr = x_ptr.add(b_idx * Q4_B128_BLOCK_SIZE);

        let mut acc0 = _mm256_setzero_ps();
        let mut acc1 = _mm256_setzero_ps();

        for g in 0..8 {
            // 8 packed bytes -> 16 interleaved 4-bit weights
            let raw = _mm_loadl_epi64(p_ptr.add(g * 8) as *const __m128i);
            let lo = _mm_and_si128(raw, mask_lo);
            let hi = _mm_and_si128(_mm_srli_epi16(raw, 4), mask_lo);
            let inter = _mm_sub_epi8(_mm_unpacklo_epi8(lo, hi), bias8);

            let w0 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(inter));
            let x0 = _mm256_loadu_ps(xb_ptr.add(g * 16));
            acc0 = _mm256_fmadd_ps(w0, x0, acc0);

            let inter_hi = _mm_srli_si128(inter, 8);
            let w1 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(inter_hi));
            let x1 = _mm256_loadu_ps(xb_ptr.add(g * 16 + 8));
            acc1 = _mm256_fmadd_ps(w1, x1, acc1);
        }

        sum += hsum256_ps(_mm256_add_ps(acc0, acc1)) * scale;
    }
    sum
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn dot_q8_0_aligned_avx2(row_bytes: &[u8], x: &[f32]) -> f32 {
    use std::arch::x86_64::*;
    let n_blocks = x.len() / Q8_0_BLOCK_SIZE;
    let mut sum = 0.0f32;
    let x_ptr = x.as_ptr();
    let r_ptr = row_bytes.as_ptr();

    for b_idx in 0..n_blocks {
        let blk_ptr = r_ptr.add(b_idx * Q8_0_BLOCK_BYTES);
        let scale_bits = u16::from_le_bytes([*blk_ptr, *blk_ptr.add(1)]);
        let scale = f16_to_f32(scale_bits);
        let q_ptr = blk_ptr.add(2);
        let xb_ptr = x_ptr.add(b_idx * Q8_0_BLOCK_SIZE);

        let q01 = _mm_loadu_si128(q_ptr as *const __m128i);
        let q23 = _mm_loadu_si128(q_ptr.add(16) as *const __m128i);

        let w0 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(q01));
        let w1 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(_mm_srli_si128(q01, 8)));
        let w2 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(q23));
        let w3 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(_mm_srli_si128(q23, 8)));

        let mut acc0 = _mm256_mul_ps(w0, _mm256_loadu_ps(xb_ptr));
        let mut acc1 = _mm256_mul_ps(w1, _mm256_loadu_ps(xb_ptr.add(8)));
        acc0 = _mm256_fmadd_ps(w2, _mm256_loadu_ps(xb_ptr.add(16)), acc0);
        acc1 = _mm256_fmadd_ps(w3, _mm256_loadu_ps(xb_ptr.add(24)), acc1);

        sum += hsum256_ps(_mm256_add_ps(acc0, acc1)) * scale;
    }
    sum
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma,f16c")]
unsafe fn dot_fp16_avx2_f16c(row_bytes: &[u8], x: &[f32]) -> f32 {
    use std::arch::x86_64::*;
    let cols = x.len();
    let chunks = cols / 8;
    let mut acc = _mm256_setzero_ps();
    let r_ptr = row_bytes.as_ptr();
    let x_ptr = x.as_ptr();
    for i in 0..chunks {
        let h8 = _mm_loadu_si128(r_ptr.add(i * 16) as *const __m128i);
        let w8 = _mm256_cvtph_ps(h8);
        let x8 = _mm256_loadu_ps(x_ptr.add(i * 8));
        acc = _mm256_fmadd_ps(w8, x8, acc);
    }
    let mut sum = hsum256_ps(acc);
    for c in (chunks * 8)..cols {
        sum += read_f16_le(row_bytes, c * 2) * x[c];
    }
    sum
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn dot_q4_b128_aligned_neon(row_bytes: &[u8], x: &[f32]) -> f32 {
    use std::arch::aarch64::*;
    let n_blocks = x.len() / Q4_B128_BLOCK_SIZE;
    let mask_lo = vdup_n_u8(0x0F);
    let bias8 = vdupq_n_s8(8);
    let mut sum = 0.0f32;
    let x_ptr = x.as_ptr();
    let r_ptr = row_bytes.as_ptr();

    for b_idx in 0..n_blocks {
        let blk_ptr = r_ptr.add(b_idx * Q4_B128_BLOCK_BYTES);
        let scale = f16_to_f32(u16::from_le_bytes([*blk_ptr, *blk_ptr.add(1)]));
        let p_ptr = blk_ptr.add(2);
        let xb_ptr = x_ptr.add(b_idx * Q4_B128_BLOCK_SIZE);

        let mut acc0 = vdupq_n_f32(0.0);
        let mut acc1 = vdupq_n_f32(0.0);

        for g in 0..8 {
            let raw = vld1_u8(p_ptr.add(g * 8));
            let lo = vand_u8(raw, mask_lo);
            let hi = vshr_n_u8(raw, 4);
            let z0 = vzip1_u8(lo, hi);
            let z1 = vzip2_u8(lo, hi);
            let s16 = vsubq_s8(vreinterpretq_s8_u8(vcombine_u8(z0, z1)), bias8);

            let lo16 = vmovl_s8(vget_low_s8(s16));
            let hi16 = vmovl_s8(vget_high_s8(s16));

            let w0 = vcvtq_f32_s32(vmovl_s16(vget_low_s16(lo16)));
            let w1 = vcvtq_f32_s32(vmovl_s16(vget_high_s16(lo16)));
            let w2 = vcvtq_f32_s32(vmovl_s16(vget_low_s16(hi16)));
            let w3 = vcvtq_f32_s32(vmovl_s16(vget_high_s16(hi16)));

            acc0 = vfmaq_f32(acc0, w0, vld1q_f32(xb_ptr.add(g * 16)));
            acc1 = vfmaq_f32(acc1, w1, vld1q_f32(xb_ptr.add(g * 16 + 4)));
            acc0 = vfmaq_f32(acc0, w2, vld1q_f32(xb_ptr.add(g * 16 + 8)));
            acc1 = vfmaq_f32(acc1, w3, vld1q_f32(xb_ptr.add(g * 16 + 12)));
        }
        sum += vaddvq_f32(vaddq_f32(acc0, acc1)) * scale;
    }
    sum
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn dot_q8_0_aligned_neon(row_bytes: &[u8], x: &[f32]) -> f32 {
    use std::arch::aarch64::*;
    let n_blocks = x.len() / Q8_0_BLOCK_SIZE;
    let mut sum = 0.0f32;
    let x_ptr = x.as_ptr();
    let r_ptr = row_bytes.as_ptr();

    for b_idx in 0..n_blocks {
        let blk_ptr = r_ptr.add(b_idx * Q8_0_BLOCK_BYTES);
        let scale = f16_to_f32(u16::from_le_bytes([*blk_ptr, *blk_ptr.add(1)]));
        let q_ptr = blk_ptr.add(2) as *const i8;
        let xb_ptr = x_ptr.add(b_idx * Q8_0_BLOCK_SIZE);

        let mut acc0 = vdupq_n_f32(0.0);
        let mut acc1 = vdupq_n_f32(0.0);

        for half in 0..2 {
            let q16 = vld1q_s8(q_ptr.add(half * 16));
            let lo16 = vmovl_s8(vget_low_s8(q16));
            let hi16 = vmovl_s8(vget_high_s8(q16));
            let w0 = vcvtq_f32_s32(vmovl_s16(vget_low_s16(lo16)));
            let w1 = vcvtq_f32_s32(vmovl_s16(vget_high_s16(lo16)));
            let w2 = vcvtq_f32_s32(vmovl_s16(vget_low_s16(hi16)));
            let w3 = vcvtq_f32_s32(vmovl_s16(vget_high_s16(hi16)));

            let base = half * 16;
            acc0 = vfmaq_f32(acc0, w0, vld1q_f32(xb_ptr.add(base)));
            acc1 = vfmaq_f32(acc1, w1, vld1q_f32(xb_ptr.add(base + 4)));
            acc0 = vfmaq_f32(acc0, w2, vld1q_f32(xb_ptr.add(base + 8)));
            acc1 = vfmaq_f32(acc1, w3, vld1q_f32(xb_ptr.add(base + 12)));
        }
        sum += vaddvq_f32(vaddq_f32(acc0, acc1)) * scale;
    }
    sum
}

fn matvec_q4_rows(w_data: &[u8], row_bytes: usize, x: &[f32], out: &mut [f32]) {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
            for (r, slot) in out.iter_mut().enumerate() {
                let row = &w_data[r * row_bytes..(r + 1) * row_bytes];
                *slot = unsafe { dot_q4_b128_aligned_avx2(row, x) };
            }
            return;
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        for (r, slot) in out.iter_mut().enumerate() {
            let row = &w_data[r * row_bytes..(r + 1) * row_bytes];
            *slot = unsafe { dot_q4_b128_aligned_neon(row, x) };
        }
        return;
    }
    #[allow(unreachable_code)]
    for (r, slot) in out.iter_mut().enumerate() {
        let row = &w_data[r * row_bytes..(r + 1) * row_bytes];
        *slot = dot_q4_b128_aligned(row, x);
    }
}

fn matvec_q8_rows(w_data: &[u8], row_bytes: usize, x: &[f32], out: &mut [f32]) {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
            for (r, slot) in out.iter_mut().enumerate() {
                let row = &w_data[r * row_bytes..(r + 1) * row_bytes];
                *slot = unsafe { dot_q8_0_aligned_avx2(row, x) };
            }
            return;
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        for (r, slot) in out.iter_mut().enumerate() {
            let row = &w_data[r * row_bytes..(r + 1) * row_bytes];
            *slot = unsafe { dot_q8_0_aligned_neon(row, x) };
        }
        return;
    }
    #[allow(unreachable_code)]
    for (r, slot) in out.iter_mut().enumerate() {
        let row = &w_data[r * row_bytes..(r + 1) * row_bytes];
        *slot = dot_q8_0_aligned(row, x);
    }
}

fn matvec_fp16_rows(w_data: &[u8], row_bytes: usize, x: &[f32], out: &mut [f32]) {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
            && std::arch::is_x86_feature_detected!("f16c")
        {
            for (r, slot) in out.iter_mut().enumerate() {
                let row = &w_data[r * row_bytes..(r + 1) * row_bytes];
                *slot = unsafe { dot_fp16_avx2_f16c(row, x) };
            }
            return;
        }
    }
    for (r, slot) in out.iter_mut().enumerate() {
        let row = &w_data[r * row_bytes..(r + 1) * row_bytes];
        let mut sum = 0.0f32;
        for (c, &xv) in x.iter().enumerate() {
            sum += read_f16_le(row, c * 2) * xv;
        }
        *slot = sum;
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn parallel_rows<F>(w_data: &[u8], row_bytes: usize, out: &mut [f32], f: F)
where
    F: Fn(&[u8], &mut [f32]) + Sync,
{
    let rows = out.len();
    let n_threads = if rows >= 2048 {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .clamp(1, 4)
    } else {
        1
    };
    if n_threads <= 1 {
        f(w_data, out);
        return;
    }
    let chunk = rows.div_ceil(n_threads);
    std::thread::scope(|s| {
        let mut rem_out = out;
        let mut rem_w = w_data;
        while !rem_out.is_empty() {
            let take = chunk.min(rem_out.len());
            let (o_head, o_tail) = rem_out.split_at_mut(take);
            let (w_head, w_tail) = rem_w.split_at(take * row_bytes);
            rem_out = o_tail;
            rem_w = w_tail;
            let f_ref = &f;
            s.spawn(move || f_ref(w_head, o_head));
        }
    });
}

#[cfg(target_arch = "wasm32")]
fn parallel_rows<F>(w_data: &[u8], _row_bytes: usize, out: &mut [f32], f: F)
where
    F: Fn(&[u8], &mut [f32]),
{
    f(w_data, out);
}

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
                parallel_rows(w_data, row_bytes, out, |w_slice, o_slice| {
                    matvec_q4_rows(w_slice, row_bytes, x, o_slice);
                });
            } else {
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
                parallel_rows(w_data, row_bytes, out, |w_slice, o_slice| {
                    matvec_q8_rows(w_slice, row_bytes, x, o_slice);
                });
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
            parallel_rows(w_data, row_bytes, out, |w_slice, o_slice| {
                matvec_fp16_rows(w_slice, row_bytes, x, o_slice);
            });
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
