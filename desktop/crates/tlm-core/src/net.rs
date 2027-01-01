//! Dependency free inference for the character level encoder/decoder transformer.
//!
//! Weights stay int8 in memory (about 6 MB) and are expanded on the fly inside the dot product, so the whole
//! model costs its file size in RAM. Activations are f32. The decoder keeps a key/value cache, which makes a
//! beam search or a teacher forced score cost one single-token step per character.

use std::collections::HashMap;
use std::sync::Arc;

struct Raw {
    dims: Vec<usize>,
    kind: u8,
    scale: f32,
    off: usize,
}

/// Parsed `*.tlmw` file: name to tensor, all payloads referencing one shared buffer.
pub struct Weights {
    data: Arc<Vec<u8>>,
    t: HashMap<String, Raw>,
}

fn rd_u16(b: &[u8], o: usize) -> usize {
    u16::from_le_bytes([b[o], b[o + 1]]) as usize
}
fn rd_u32(b: &[u8], o: usize) -> usize {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) as usize
}
fn rd_f32(b: &[u8], o: usize) -> f32 {
    f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

impl Weights {
    pub fn parse(bytes: Vec<u8>) -> Result<Weights, String> {
        let b = &bytes;
        if b.len() < 8 || &b[..4] != b"TLW1" {
            return Err("bad weight file".into());
        }
        let n = rd_u32(b, 4);
        let mut o = 8;
        let mut t = HashMap::with_capacity(n);
        for _ in 0..n {
            let nl = rd_u16(b, o);
            o += 2;
            let name = String::from_utf8_lossy(&b[o..o + nl]).into_owned();
            o += nl;
            let kind = b[o];
            let nd = b[o + 1] as usize;
            o += 2;
            let mut dims = Vec::with_capacity(nd);
            for _ in 0..nd {
                dims.push(rd_u32(b, o));
                o += 4;
            }
            let cnt: usize = dims.iter().product();
            let (scale, size) = match kind {
                0 => (1.0, cnt * 4),
                1 => {
                    let s = rd_f32(b, o);
                    o += 4;
                    (s, cnt)
                }
                _ => {
                    let rows = dims[0];
                    o += rows * 4;
                    (1.0, cnt)
                }
            };
            if o + size > b.len() {
                return Err("truncated weight file".into());
            }
            t.insert(name, Raw { dims, kind, scale, off: o });
            o += size;
        }
        Ok(Weights { data: Arc::new(bytes), t })
    }

    fn raw(&self, name: &str) -> &Raw {
        self.t.get(name).unwrap_or_else(|| panic!("missing tensor {name}"))
    }

    fn floats(&self, name: &str) -> Vec<f32> {
        let r = self.raw(name);
        let n: usize = r.dims.iter().product();
        match r.kind {
            0 => (0..n).map(|i| rd_f32(&self.data, r.off + 4 * i)).collect(),
            _ => (0..n).map(|i| self.data[r.off + i] as i8 as f32 * r.scale).collect(),
        }
    }

    fn lin(&self, p: &str) -> Lin {
        let r = self.raw(&format!("{p}.weight"));
        Lin { data: self.data.clone(), off: r.off, scale: r.scale, n_out: r.dims[0], n_in: r.dims[1], b: self.floats(&format!("{p}.bias")) }
    }

    fn norm(&self, p: &str) -> LNorm {
        LNorm { g: self.floats(&format!("{p}.weight")), b: self.floats(&format!("{p}.bias")) }
    }
}

struct Lin {
    data: Arc<Vec<u8>>,
    off: usize,
    scale: f32,
    n_out: usize,
    n_in: usize,
    b: Vec<f32>,
}

fn dot_i8_scalar(w: &[i8], x: &[i8]) -> i32 {
    w.iter().zip(x).map(|(a, b)| *a as i32 * *b as i32).sum()
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn dot_i8_avx2(w: &[i8], x: &[i8]) -> i32 {
    use std::arch::x86_64::*;
    let n = w.len().min(x.len());
    let ones = _mm256_set1_epi16(1);
    let mut acc = _mm256_setzero_si256();
    let mut i = 0;
    while i + 32 <= n {
        let a = _mm256_loadu_si256(w.as_ptr().add(i) as *const __m256i);
        let b = _mm256_loadu_si256(x.as_ptr().add(i) as *const __m256i);
        // |w| as the unsigned operand, x carrying w's sign: the products stay exact.
        let p = _mm256_maddubs_epi16(_mm256_sign_epi8(a, a), _mm256_sign_epi8(b, a));
        acc = _mm256_add_epi32(acc, _mm256_madd_epi16(p, ones));
        i += 32;
    }
    let lo = _mm256_castsi256_si128(acc);
    let hi = _mm256_extracti128_si256(acc, 1);
    let s = _mm_add_epi32(lo, hi);
    let s = _mm_add_epi32(s, _mm_shuffle_epi32(s, 0b01_00_11_10));
    let s = _mm_add_epi32(s, _mm_shuffle_epi32(s, 0b10_11_00_01));
    _mm_cvtsi128_si32(s) + dot_i8_scalar(&w[i..n], &x[i..n])
}

#[cfg(target_arch = "aarch64")]
fn dot_i8_neon(w: &[i8], x: &[i8]) -> i32 {
    use std::arch::aarch64::*;
    let n = w.len().min(x.len());
    let mut i = 0;
    // SAFETY: NEON is part of the aarch64 baseline and every load stays inside the slices.
    unsafe {
        let mut acc = vdupq_n_s32(0);
        while i + 16 <= n {
            let a = vld1q_s8(w.as_ptr().add(i));
            let b = vld1q_s8(x.as_ptr().add(i));
            acc = vpadalq_s16(acc, vmull_s8(vget_low_s8(a), vget_low_s8(b)));
            acc = vpadalq_s16(acc, vmull_s8(vget_high_s8(a), vget_high_s8(b)));
            i += 16;
        }
        vaddvq_s32(acc) + dot_i8_scalar(&w[i..n], &x[i..n])
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn hsum4_avx2(
    a0: std::arch::x86_64::__m256i,
    a1: std::arch::x86_64::__m256i,
    a2: std::arch::x86_64::__m256i,
    a3: std::arch::x86_64::__m256i,
) -> std::arch::x86_64::__m128i {
    use std::arch::x86_64::*;
    let h01 = _mm256_hadd_epi32(a0, a1);
    let h23 = _mm256_hadd_epi32(a2, a3);
    let h = _mm256_hadd_epi32(h01, h23);
    _mm_add_epi32(_mm256_castsi256_si128(h), _mm256_extracti128_si256(h, 1))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn mv_i8_avx2(w: &[i8], n: usize, xq: &[i8], b: &[f32], k: f32, y: &mut [f32]) {
    use std::arch::x86_64::*;
    let n_out = y.len();
    debug_assert_eq!(w.len(), n_out * n);
    debug_assert_eq!(b.len(), n_out);
    let ones = _mm256_set1_epi16(1);
    let vk = _mm_set1_ps(k);
    let x_ptr = xq.as_ptr();
    let mut o = 0;
    while o + 4 <= n_out {
        let r0 = w.as_ptr().add(o * n);
        let r1 = r0.add(n);
        let r2 = r1.add(n);
        let r3 = r2.add(n);
        let mut acc0 = _mm256_setzero_si256();
        let mut acc1 = _mm256_setzero_si256();
        let mut acc2 = _mm256_setzero_si256();
        let mut acc3 = _mm256_setzero_si256();
        let mut i = 0;
        while i + 32 <= n {
            let bx = _mm256_loadu_si256(x_ptr.add(i) as *const __m256i);

            let a0 = _mm256_loadu_si256(r0.add(i) as *const __m256i);
            let p0 = _mm256_maddubs_epi16(_mm256_abs_epi8(a0), _mm256_sign_epi8(bx, a0));
            acc0 = _mm256_add_epi32(acc0, _mm256_madd_epi16(p0, ones));

            let a1 = _mm256_loadu_si256(r1.add(i) as *const __m256i);
            let p1 = _mm256_maddubs_epi16(_mm256_abs_epi8(a1), _mm256_sign_epi8(bx, a1));
            acc1 = _mm256_add_epi32(acc1, _mm256_madd_epi16(p1, ones));

            let a2 = _mm256_loadu_si256(r2.add(i) as *const __m256i);
            let p2 = _mm256_maddubs_epi16(_mm256_abs_epi8(a2), _mm256_sign_epi8(bx, a2));
            acc2 = _mm256_add_epi32(acc2, _mm256_madd_epi16(p2, ones));

            let a3 = _mm256_loadu_si256(r3.add(i) as *const __m256i);
            let p3 = _mm256_maddubs_epi16(_mm256_abs_epi8(a3), _mm256_sign_epi8(bx, a3));
            acc3 = _mm256_add_epi32(acc3, _mm256_madd_epi16(p3, ones));

            i += 32;
        }
        let mut sums = hsum4_avx2(acc0, acc1, acc2, acc3);
        if i < n {
            let xt = &xq[i..n];
            let tail = _mm_setr_epi32(
                dot_i8_scalar(&w[o * n + i..o * n + n], xt),
                dot_i8_scalar(&w[(o + 1) * n + i..(o + 1) * n + n], xt),
                dot_i8_scalar(&w[(o + 2) * n + i..(o + 2) * n + n], xt),
                dot_i8_scalar(&w[(o + 3) * n + i..(o + 3) * n + n], xt),
            );
            sums = _mm_add_epi32(sums, tail);
        }
        let f = _mm_add_ps(_mm_mul_ps(_mm_cvtepi32_ps(sums), vk), _mm_loadu_ps(b.as_ptr().add(o)));
        _mm_storeu_ps(y.as_mut_ptr().add(o), f);
        o += 4;
    }
    while o < n_out {
        let row = &w[o * n..(o + 1) * n];
        y[o] = dot_i8_avx2(row, xq) as f32 * k + b[o];
        o += 1;
    }
}

#[cfg(target_arch = "aarch64")]
fn mv_i8_neon(w: &[i8], n: usize, xq: &[i8], b: &[f32], k: f32, y: &mut [f32]) {
    use std::arch::aarch64::*;
    let n_out = y.len();
    debug_assert_eq!(w.len(), n_out * n);
    debug_assert_eq!(b.len(), n_out);
    let mut o = 0;
    // SAFETY: NEON is part of the aarch64 baseline and all loads/stores stay within the slices.
    unsafe {
        let vk = vdupq_n_f32(k);
        while o + 4 <= n_out {
            let r0 = w.as_ptr().add(o * n);
            let r1 = r0.add(n);
            let r2 = r1.add(n);
            let r3 = r2.add(n);
            let mut acc0 = vdupq_n_s32(0);
            let mut acc1 = vdupq_n_s32(0);
            let mut acc2 = vdupq_n_s32(0);
            let mut acc3 = vdupq_n_s32(0);
            let mut i = 0;
            while i + 16 <= n {
                let bx = vld1q_s8(xq.as_ptr().add(i));
                let bx_lo = vget_low_s8(bx);
                let bx_hi = vget_high_s8(bx);

                let a0 = vld1q_s8(r0.add(i));
                acc0 = vpadalq_s16(acc0, vmull_s8(vget_low_s8(a0), bx_lo));
                acc0 = vpadalq_s16(acc0, vmull_s8(vget_high_s8(a0), bx_hi));

                let a1 = vld1q_s8(r1.add(i));
                acc1 = vpadalq_s16(acc1, vmull_s8(vget_low_s8(a1), bx_lo));
                acc1 = vpadalq_s16(acc1, vmull_s8(vget_high_s8(a1), bx_hi));

                let a2 = vld1q_s8(r2.add(i));
                acc2 = vpadalq_s16(acc2, vmull_s8(vget_low_s8(a2), bx_lo));
                acc2 = vpadalq_s16(acc2, vmull_s8(vget_high_s8(a2), bx_hi));

                let a3 = vld1q_s8(r3.add(i));
                acc3 = vpadalq_s16(acc3, vmull_s8(vget_low_s8(a3), bx_lo));
                acc3 = vpadalq_s16(acc3, vmull_s8(vget_high_s8(a3), bx_hi));

                i += 16;
            }
            let p01 = vpaddq_s32(acc0, acc1);
            let p23 = vpaddq_s32(acc2, acc3);
            let mut sums = vpaddq_s32(p01, p23);
            if i < n {
                let xt = &xq[i..n];
                let tail = [
                    dot_i8_scalar(&w[o * n + i..o * n + n], xt),
                    dot_i8_scalar(&w[(o + 1) * n + i..(o + 1) * n + n], xt),
                    dot_i8_scalar(&w[(o + 2) * n + i..(o + 2) * n + n], xt),
                    dot_i8_scalar(&w[(o + 3) * n + i..(o + 3) * n + n], xt),
                ];
                sums = vaddq_s32(sums, vld1q_s32(tail.as_ptr()));
            }
            let f = vaddq_f32(vmulq_f32(vcvtq_f32_s32(sums), vk), vld1q_f32(b.as_ptr().add(o)));
            vst1q_f32(y.as_mut_ptr().add(o), f);
            o += 4;
        }
    }
    while o < n_out {
        let row = &w[o * n..(o + 1) * n];
        y[o] = dot_i8_neon(row, xq) as f32 * k + b[o];
        o += 1;
    }
}

/// Output-row tile size for cache-blocked batched GEMM (32 * 768 = 24 KiB fits in L1d).
const MM_ROW_TILE: usize = 32;

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn mm_i8_avx2(w: &[i8], n_out: usize, n: usize, qxs: &[QuantInput], b: &[f32], w_scale: f32, y: &mut [f32]) {
    use std::arch::x86_64::*;
    let batch = qxs.len();
    let ones = _mm256_set1_epi16(1);
    let mut o0 = 0;
    while o0 < n_out {
        let o_end = (o0 + MM_ROW_TILE).min(n_out);
        let mut o = o0;
        while o + 4 <= o_end {
            let r0 = w.as_ptr().add(o * n);
            let r1 = r0.add(n);
            let r2 = r1.add(n);
            let r3 = r2.add(n);
            let vb = _mm_loadu_ps(b.as_ptr().add(o));

            let mut bi = 0;
            while bi + 2 <= batch {
                let x0 = qxs[bi].xq.as_ptr();
                let x1 = qxs[bi + 1].xq.as_ptr();
                let mut c00 = _mm256_setzero_si256();
                let mut c01 = _mm256_setzero_si256();
                let mut c10 = _mm256_setzero_si256();
                let mut c11 = _mm256_setzero_si256();
                let mut c20 = _mm256_setzero_si256();
                let mut c21 = _mm256_setzero_si256();
                let mut c30 = _mm256_setzero_si256();
                let mut c31 = _mm256_setzero_si256();

                let mut i = 0;
                while i + 32 <= n {
                    let bx0 = _mm256_loadu_si256(x0.add(i) as *const __m256i);
                    let bx1 = _mm256_loadu_si256(x1.add(i) as *const __m256i);

                    let a0 = _mm256_loadu_si256(r0.add(i) as *const __m256i);
                    let u0 = _mm256_abs_epi8(a0);
                    c00 = _mm256_add_epi32(c00, _mm256_madd_epi16(_mm256_maddubs_epi16(u0, _mm256_sign_epi8(bx0, a0)), ones));
                    c01 = _mm256_add_epi32(c01, _mm256_madd_epi16(_mm256_maddubs_epi16(u0, _mm256_sign_epi8(bx1, a0)), ones));

                    let a1 = _mm256_loadu_si256(r1.add(i) as *const __m256i);
                    let u1 = _mm256_abs_epi8(a1);
                    c10 = _mm256_add_epi32(c10, _mm256_madd_epi16(_mm256_maddubs_epi16(u1, _mm256_sign_epi8(bx0, a1)), ones));
                    c11 = _mm256_add_epi32(c11, _mm256_madd_epi16(_mm256_maddubs_epi16(u1, _mm256_sign_epi8(bx1, a1)), ones));

                    let a2 = _mm256_loadu_si256(r2.add(i) as *const __m256i);
                    let u2 = _mm256_abs_epi8(a2);
                    c20 = _mm256_add_epi32(c20, _mm256_madd_epi16(_mm256_maddubs_epi16(u2, _mm256_sign_epi8(bx0, a2)), ones));
                    c21 = _mm256_add_epi32(c21, _mm256_madd_epi16(_mm256_maddubs_epi16(u2, _mm256_sign_epi8(bx1, a2)), ones));

                    let a3 = _mm256_loadu_si256(r3.add(i) as *const __m256i);
                    let u3 = _mm256_abs_epi8(a3);
                    c30 = _mm256_add_epi32(c30, _mm256_madd_epi16(_mm256_maddubs_epi16(u3, _mm256_sign_epi8(bx0, a3)), ones));
                    c31 = _mm256_add_epi32(c31, _mm256_madd_epi16(_mm256_maddubs_epi16(u3, _mm256_sign_epi8(bx1, a3)), ones));

                    i += 32;
                }
                let mut s0 = hsum4_avx2(c00, c10, c20, c30);
                let mut s1 = hsum4_avx2(c01, c11, c21, c31);
                if i < n {
                    let xt0 = &qxs[bi].xq[i..n];
                    let xt1 = &qxs[bi + 1].xq[i..n];
                    s0 = _mm_add_epi32(
                        s0,
                        _mm_setr_epi32(
                            dot_i8_scalar(&w[o * n + i..o * n + n], xt0),
                            dot_i8_scalar(&w[(o + 1) * n + i..(o + 1) * n + n], xt0),
                            dot_i8_scalar(&w[(o + 2) * n + i..(o + 2) * n + n], xt0),
                            dot_i8_scalar(&w[(o + 3) * n + i..(o + 3) * n + n], xt0),
                        ),
                    );
                    s1 = _mm_add_epi32(
                        s1,
                        _mm_setr_epi32(
                            dot_i8_scalar(&w[o * n + i..o * n + n], xt1),
                            dot_i8_scalar(&w[(o + 1) * n + i..(o + 1) * n + n], xt1),
                            dot_i8_scalar(&w[(o + 2) * n + i..(o + 2) * n + n], xt1),
                            dot_i8_scalar(&w[(o + 3) * n + i..(o + 3) * n + n], xt1),
                        ),
                    );
                }
                let vk0 = _mm_set1_ps(qxs[bi].scale * w_scale);
                let vk1 = _mm_set1_ps(qxs[bi + 1].scale * w_scale);
                let f0 = _mm_add_ps(_mm_mul_ps(_mm_cvtepi32_ps(s0), vk0), vb);
                let f1 = _mm_add_ps(_mm_mul_ps(_mm_cvtepi32_ps(s1), vk1), vb);
                _mm_storeu_ps(y.as_mut_ptr().add(bi * n_out + o), f0);
                _mm_storeu_ps(y.as_mut_ptr().add((bi + 1) * n_out + o), f1);
                bi += 2;
            }
            if bi < batch {
                let x0 = qxs[bi].xq.as_ptr();
                let mut acc0 = _mm256_setzero_si256();
                let mut acc1 = _mm256_setzero_si256();
                let mut acc2 = _mm256_setzero_si256();
                let mut acc3 = _mm256_setzero_si256();
                let mut i = 0;
                while i + 32 <= n {
                    let bx = _mm256_loadu_si256(x0.add(i) as *const __m256i);

                    let a0 = _mm256_loadu_si256(r0.add(i) as *const __m256i);
                    acc0 = _mm256_add_epi32(acc0, _mm256_madd_epi16(_mm256_maddubs_epi16(_mm256_abs_epi8(a0), _mm256_sign_epi8(bx, a0)), ones));

                    let a1 = _mm256_loadu_si256(r1.add(i) as *const __m256i);
                    acc1 = _mm256_add_epi32(acc1, _mm256_madd_epi16(_mm256_maddubs_epi16(_mm256_abs_epi8(a1), _mm256_sign_epi8(bx, a1)), ones));

                    let a2 = _mm256_loadu_si256(r2.add(i) as *const __m256i);
                    acc2 = _mm256_add_epi32(acc2, _mm256_madd_epi16(_mm256_maddubs_epi16(_mm256_abs_epi8(a2), _mm256_sign_epi8(bx, a2)), ones));

                    let a3 = _mm256_loadu_si256(r3.add(i) as *const __m256i);
                    acc3 = _mm256_add_epi32(acc3, _mm256_madd_epi16(_mm256_maddubs_epi16(_mm256_abs_epi8(a3), _mm256_sign_epi8(bx, a3)), ones));

                    i += 32;
                }
                let mut sums = hsum4_avx2(acc0, acc1, acc2, acc3);
                if i < n {
                    let xt = &qxs[bi].xq[i..n];
                    sums = _mm_add_epi32(
                        sums,
                        _mm_setr_epi32(
                            dot_i8_scalar(&w[o * n + i..o * n + n], xt),
                            dot_i8_scalar(&w[(o + 1) * n + i..(o + 1) * n + n], xt),
                            dot_i8_scalar(&w[(o + 2) * n + i..(o + 2) * n + n], xt),
                            dot_i8_scalar(&w[(o + 3) * n + i..(o + 3) * n + n], xt),
                        ),
                    );
                }
                let vk = _mm_set1_ps(qxs[bi].scale * w_scale);
                let f = _mm_add_ps(_mm_mul_ps(_mm_cvtepi32_ps(sums), vk), vb);
                _mm_storeu_ps(y.as_mut_ptr().add(bi * n_out + o), f);
            }
            o += 4;
        }
        while o < o_end {
            let row = &w[o * n..(o + 1) * n];
            let bo = b[o];
            for (bi, qx) in qxs.iter().enumerate() {
                y[bi * n_out + o] = dot_i8_avx2(row, &qx.xq[..n]) as f32 * (qx.scale * w_scale) + bo;
            }
            o += 1;
        }
        o0 = o_end;
    }
}

#[cfg(target_arch = "aarch64")]
fn mm_i8_neon(w: &[i8], n_out: usize, n: usize, qxs: &[QuantInput], b: &[f32], w_scale: f32, y: &mut [f32]) {
    use std::arch::aarch64::*;
    let batch = qxs.len();
    let mut o0 = 0;
    while o0 < n_out {
        let o_end = (o0 + MM_ROW_TILE).min(n_out);
        let mut o = o0;
        // SAFETY: NEON is part of the aarch64 baseline and all loads/stores stay within the slices.
        unsafe {
            while o + 4 <= o_end {
                let r0 = w.as_ptr().add(o * n);
                let r1 = r0.add(n);
                let r2 = r1.add(n);
                let r3 = r2.add(n);
                let vb = vld1q_f32(b.as_ptr().add(o));

                let mut bi = 0;
                while bi + 2 <= batch {
                    let x0 = qxs[bi].xq.as_ptr();
                    let x1 = qxs[bi + 1].xq.as_ptr();
                    let mut c00 = vdupq_n_s32(0);
                    let mut c01 = vdupq_n_s32(0);
                    let mut c10 = vdupq_n_s32(0);
                    let mut c11 = vdupq_n_s32(0);
                    let mut c20 = vdupq_n_s32(0);
                    let mut c21 = vdupq_n_s32(0);
                    let mut c30 = vdupq_n_s32(0);
                    let mut c31 = vdupq_n_s32(0);

                    let mut i = 0;
                    while i + 16 <= n {
                        let bx0 = vld1q_s8(x0.add(i));
                        let bx0_lo = vget_low_s8(bx0);
                        let bx0_hi = vget_high_s8(bx0);
                        let bx1 = vld1q_s8(x1.add(i));
                        let bx1_lo = vget_low_s8(bx1);
                        let bx1_hi = vget_high_s8(bx1);

                        let a0 = vld1q_s8(r0.add(i));
                        let a0_lo = vget_low_s8(a0);
                        let a0_hi = vget_high_s8(a0);
                        c00 = vpadalq_s16(c00, vmull_s8(a0_lo, bx0_lo));
                        c00 = vpadalq_s16(c00, vmull_s8(a0_hi, bx0_hi));
                        c01 = vpadalq_s16(c01, vmull_s8(a0_lo, bx1_lo));
                        c01 = vpadalq_s16(c01, vmull_s8(a0_hi, bx1_hi));

                        let a1 = vld1q_s8(r1.add(i));
                        let a1_lo = vget_low_s8(a1);
                        let a1_hi = vget_high_s8(a1);
                        c10 = vpadalq_s16(c10, vmull_s8(a1_lo, bx0_lo));
                        c10 = vpadalq_s16(c10, vmull_s8(a1_hi, bx0_hi));
                        c11 = vpadalq_s16(c11, vmull_s8(a1_lo, bx1_lo));
                        c11 = vpadalq_s16(c11, vmull_s8(a1_hi, bx1_hi));

                        let a2 = vld1q_s8(r2.add(i));
                        let a2_lo = vget_low_s8(a2);
                        let a2_hi = vget_high_s8(a2);
                        c20 = vpadalq_s16(c20, vmull_s8(a2_lo, bx0_lo));
                        c20 = vpadalq_s16(c20, vmull_s8(a2_hi, bx0_hi));
                        c21 = vpadalq_s16(c21, vmull_s8(a2_lo, bx1_lo));
                        c21 = vpadalq_s16(c21, vmull_s8(a2_hi, bx1_hi));

                        let a3 = vld1q_s8(r3.add(i));
                        let a3_lo = vget_low_s8(a3);
                        let a3_hi = vget_high_s8(a3);
                        c30 = vpadalq_s16(c30, vmull_s8(a3_lo, bx0_lo));
                        c30 = vpadalq_s16(c30, vmull_s8(a3_hi, bx0_hi));
                        c31 = vpadalq_s16(c31, vmull_s8(a3_lo, bx1_lo));
                        c31 = vpadalq_s16(c31, vmull_s8(a3_hi, bx1_hi));

                        i += 16;
                    }
                    let mut s0 = vpaddq_s32(vpaddq_s32(c00, c10), vpaddq_s32(c20, c30));
                    let mut s1 = vpaddq_s32(vpaddq_s32(c01, c11), vpaddq_s32(c21, c31));
                    if i < n {
                        let xt0 = &qxs[bi].xq[i..n];
                        let xt1 = &qxs[bi + 1].xq[i..n];
                        let t0 = [
                            dot_i8_scalar(&w[o * n + i..o * n + n], xt0),
                            dot_i8_scalar(&w[(o + 1) * n + i..(o + 1) * n + n], xt0),
                            dot_i8_scalar(&w[(o + 2) * n + i..(o + 2) * n + n], xt0),
                            dot_i8_scalar(&w[(o + 3) * n + i..(o + 3) * n + n], xt0),
                        ];
                        let t1 = [
                            dot_i8_scalar(&w[o * n + i..o * n + n], xt1),
                            dot_i8_scalar(&w[(o + 1) * n + i..(o + 1) * n + n], xt1),
                            dot_i8_scalar(&w[(o + 2) * n + i..(o + 2) * n + n], xt1),
                            dot_i8_scalar(&w[(o + 3) * n + i..(o + 3) * n + n], xt1),
                        ];
                        s0 = vaddq_s32(s0, vld1q_s32(t0.as_ptr()));
                        s1 = vaddq_s32(s1, vld1q_s32(t1.as_ptr()));
                    }
                    let vk0 = vdupq_n_f32(qxs[bi].scale * w_scale);
                    let vk1 = vdupq_n_f32(qxs[bi + 1].scale * w_scale);
                    vst1q_f32(y.as_mut_ptr().add(bi * n_out + o), vaddq_f32(vmulq_f32(vcvtq_f32_s32(s0), vk0), vb));
                    vst1q_f32(y.as_mut_ptr().add((bi + 1) * n_out + o), vaddq_f32(vmulq_f32(vcvtq_f32_s32(s1), vk1), vb));
                    bi += 2;
                }
                if bi < batch {
                    let x0 = qxs[bi].xq.as_ptr();
                    let mut acc0 = vdupq_n_s32(0);
                    let mut acc1 = vdupq_n_s32(0);
                    let mut acc2 = vdupq_n_s32(0);
                    let mut acc3 = vdupq_n_s32(0);
                    let mut i = 0;
                    while i + 16 <= n {
                        let bx = vld1q_s8(x0.add(i));
                        let bx_lo = vget_low_s8(bx);
                        let bx_hi = vget_high_s8(bx);

                        let a0 = vld1q_s8(r0.add(i));
                        acc0 = vpadalq_s16(acc0, vmull_s8(vget_low_s8(a0), bx_lo));
                        acc0 = vpadalq_s16(acc0, vmull_s8(vget_high_s8(a0), bx_hi));

                        let a1 = vld1q_s8(r1.add(i));
                        acc1 = vpadalq_s16(acc1, vmull_s8(vget_low_s8(a1), bx_lo));
                        acc1 = vpadalq_s16(acc1, vmull_s8(vget_high_s8(a1), bx_hi));

                        let a2 = vld1q_s8(r2.add(i));
                        acc2 = vpadalq_s16(acc2, vmull_s8(vget_low_s8(a2), bx_lo));
                        acc2 = vpadalq_s16(acc2, vmull_s8(vget_high_s8(a2), bx_hi));

                        let a3 = vld1q_s8(r3.add(i));
                        acc3 = vpadalq_s16(acc3, vmull_s8(vget_low_s8(a3), bx_lo));
                        acc3 = vpadalq_s16(acc3, vmull_s8(vget_high_s8(a3), bx_hi));

                        i += 16;
                    }
                    let mut sums = vpaddq_s32(vpaddq_s32(acc0, acc1), vpaddq_s32(acc2, acc3));
                    if i < n {
                        let xt = &qxs[bi].xq[i..n];
                        let tail = [
                            dot_i8_scalar(&w[o * n + i..o * n + n], xt),
                            dot_i8_scalar(&w[(o + 1) * n + i..(o + 1) * n + n], xt),
                            dot_i8_scalar(&w[(o + 2) * n + i..(o + 2) * n + n], xt),
                            dot_i8_scalar(&w[(o + 3) * n + i..(o + 3) * n + n], xt),
                        ];
                        sums = vaddq_s32(sums, vld1q_s32(tail.as_ptr()));
                    }
                    let vk = vdupq_n_f32(qxs[bi].scale * w_scale);
                    vst1q_f32(y.as_mut_ptr().add(bi * n_out + o), vaddq_f32(vmulq_f32(vcvtq_f32_s32(sums), vk), vb));
                }
                o += 4;
            }
        }
        while o < o_end {
            let row = &w[o * n..(o + 1) * n];
            let bo = b[o];
            for (bi, qx) in qxs.iter().enumerate() {
                y[bi * n_out + o] = dot_i8_neon(row, &qx.xq[..n]) as f32 * (qx.scale * w_scale) + bo;
            }
            o += 1;
        }
        o0 = o_end;
    }
}

#[cfg(test)]
#[inline]
fn dot_i8(w: &[i8], x: &[i8]) -> i32 {
    #[cfg(target_arch = "x86_64")]
    {
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: the CPU supports AVX2.
            return unsafe { dot_i8_avx2(w, x) };
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        return dot_i8_neon(w, x);
    }
    #[allow(unreachable_code)]
    dot_i8_scalar(w, x)
}

const MAX_IN: usize = 1024;

struct QuantInput {
    xq: [i8; MAX_IN],
    len: usize,
    scale: f32,
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn quantize_i8_avx2(x: &[f32], dst: &mut [i8]) -> f32 {
    use std::arch::x86_64::*;
    let n = x.len();
    let sign_mask = _mm256_set1_ps(-0.0);
    let mut vmax = _mm256_setzero_ps();
    let mut i = 0;
    while i + 8 <= n {
        let v = _mm256_loadu_ps(x.as_ptr().add(i));
        vmax = _mm256_max_ps(vmax, _mm256_andnot_ps(sign_mask, v));
        i += 8;
    }
    let hi = _mm256_extractf128_ps(vmax, 1);
    let lo = _mm256_castps256_ps128(vmax);
    let m128 = _mm_max_ps(lo, hi);
    let m128 = _mm_max_ps(m128, _mm_movehl_ps(m128, m128));
    let m128 = _mm_max_ss(m128, _mm_shuffle_ps(m128, m128, 1));
    let mut mx = _mm_cvtss_f32(m128);
    while i < n {
        mx = mx.max(x[i].abs());
        i += 1;
    }
    let scale = if mx > 0.0 { mx / 127.0 } else { 1.0 };
    let inv = 1.0 / scale;

    let vinv = _mm256_set1_ps(inv);
    // Largest f32 strictly less than 0.5: (s + copysign(0.49999997, s)) truncated equals s.round()
    // for all finite s in [-127.0, 127.0].
    let vhalf = _mm256_set1_ps(f32::from_bits(0x3eff_ffff));
    let vmin = _mm256_set1_ps(-127.0);
    let vmax_c = _mm256_set1_ps(127.0);
    let perm = _mm256_setr_epi32(0, 4, 1, 5, 2, 6, 3, 7);

    let mut j = 0;
    while j + 32 <= n {
        macro_rules! cvt8 {
            ($off:expr) => {{
                let v = _mm256_mul_ps(_mm256_loadu_ps(x.as_ptr().add(j + $off)), vinv);
                let sgn = _mm256_and_ps(v, sign_mask);
                let r = _mm256_add_ps(v, _mm256_or_ps(vhalf, sgn));
                let c = _mm256_min_ps(_mm256_max_ps(r, vmin), vmax_c);
                _mm256_cvttps_epi32(c)
            }};
        }
        let q0 = cvt8!(0);
        let q1 = cvt8!(8);
        let q2 = cvt8!(16);
        let q3 = cvt8!(24);
        let p01 = _mm256_packs_epi32(q0, q1);
        let p23 = _mm256_packs_epi32(q2, q3);
        let packed = _mm256_packs_epi16(p01, p23);
        let ordered = _mm256_permutevar8x32_epi32(packed, perm);
        _mm256_storeu_si256(dst.as_mut_ptr().add(j) as *mut __m256i, ordered);
        j += 32;
    }
    while j < n {
        dst[j] = (x[j] * inv).round().clamp(-127.0, 127.0) as i8;
        j += 1;
    }
    scale
}

#[cfg(target_arch = "aarch64")]
fn quantize_i8_neon(x: &[f32], dst: &mut [i8]) -> f32 {
    use std::arch::aarch64::*;
    let n = x.len();
    let mut i = 0;
    // SAFETY: NEON is part of the aarch64 baseline and all loads/stores stay within the slices.
    unsafe {
        let mut vmax = vdupq_n_f32(0.0);
        while i + 4 <= n {
            let v = vabsq_f32(vld1q_f32(x.as_ptr().add(i)));
            vmax = vmaxq_f32(vmax, v);
            i += 4;
        }
        let mut mx = vmaxvq_f32(vmax);
        while i < n {
            mx = mx.max(x[i].abs());
            i += 1;
        }
        let scale = if mx > 0.0 { mx / 127.0 } else { 1.0 };
        let inv = 1.0 / scale;
        let vinv = vdupq_n_f32(inv);
        let vmin = vdupq_n_f32(-127.0);
        let vmax_c = vdupq_n_f32(127.0);
        let mut j = 0;
        while j + 16 <= n {
            let q0 = vcvtaq_s32_f32(vminq_f32(vmaxq_f32(vmulq_f32(vld1q_f32(x.as_ptr().add(j)), vinv), vmin), vmax_c));
            let q1 = vcvtaq_s32_f32(vminq_f32(vmaxq_f32(vmulq_f32(vld1q_f32(x.as_ptr().add(j + 4)), vinv), vmin), vmax_c));
            let q2 = vcvtaq_s32_f32(vminq_f32(vmaxq_f32(vmulq_f32(vld1q_f32(x.as_ptr().add(j + 8)), vinv), vmin), vmax_c));
            let q3 = vcvtaq_s32_f32(vminq_f32(vmaxq_f32(vmulq_f32(vld1q_f32(x.as_ptr().add(j + 12)), vinv), vmin), vmax_c));
            let p01 = vcombine_s16(vqmovn_s32(q0), vqmovn_s32(q1));
            let p23 = vcombine_s16(vqmovn_s32(q2), vqmovn_s32(q3));
            let packed = vcombine_s8(vqmovn_s16(p01), vqmovn_s16(p23));
            vst1q_s8(dst.as_mut_ptr().add(j), packed);
            j += 16;
        }
        while j < n {
            dst[j] = (x[j] * inv).round().clamp(-127.0, 127.0) as i8;
            j += 1;
        }
        scale
    }
}

impl QuantInput {
    #[inline]
    fn empty() -> Self {
        Self { xq: [0i8; MAX_IN], len: 0, scale: 1.0 }
    }

    #[inline]
    fn quantize_into(&mut self, x: &[f32]) {
        let n = x.len();
        debug_assert!(n <= MAX_IN);
        self.len = n;
        #[cfg(target_arch = "x86_64")]
        {
            if std::is_x86_feature_detected!("avx2") {
                // SAFETY: the CPU supports AVX2.
                self.scale = unsafe { quantize_i8_avx2(x, &mut self.xq[..n]) };
                return;
            }
        }
        #[cfg(target_arch = "aarch64")]
        {
            self.scale = quantize_i8_neon(x, &mut self.xq[..n]);
            return;
        }
        #[allow(unreachable_code)]
        {
            let mx = x.iter().fold(0f32, |m, v| m.max(v.abs()));
            let scale = if mx > 0.0 { mx / 127.0 } else { 1.0 };
            let inv = 1.0 / scale;
            for (q, v) in self.xq[..n].iter_mut().zip(x) {
                *q = (v * inv).round().clamp(-127.0, 127.0) as i8;
            }
            self.scale = scale;
        }
    }

    #[cfg(test)]
    #[inline]
    fn quantize(x: &[f32]) -> Self {
        let mut q = Self::empty();
        q.quantize_into(x);
        q
    }
}

impl Lin {
    #[inline]
    fn mv_quant(&self, qx: &QuantInput, y: &mut [f32]) {
        let n = self.n_in;
        debug_assert_eq!(qx.len, n);
        let bytes = &self.data[self.off..self.off + self.n_out * n];
        // SAFETY: u8 and i8 have identical layout.
        let w: &[i8] = unsafe { std::slice::from_raw_parts(bytes.as_ptr() as *const i8, bytes.len()) };
        let xq = &qx.xq[..n];
        let k = qx.scale * self.scale;
        #[cfg(target_arch = "x86_64")]
        {
            if std::is_x86_feature_detected!("avx2") {
                // SAFETY: the CPU supports AVX2.
                unsafe {
                    mv_i8_avx2(w, n, xq, &self.b, k, y);
                }
                return;
            }
        }
        #[cfg(target_arch = "aarch64")]
        {
            mv_i8_neon(w, n, xq, &self.b, k, y);
            return;
        }
        #[allow(unreachable_code)]
        for (o, row) in w.chunks_exact(n).enumerate() {
            y[o] = dot_i8_scalar(row, xq) as f32 * k + self.b[o];
        }
    }

    #[inline]
    fn mm_quant(&self, qxs: &[QuantInput], y: &mut [f32]) {
        let batch = qxs.len();
        if batch == 0 {
            return;
        }
        if batch == 1 {
            self.mv_quant(&qxs[0], &mut y[..self.n_out]);
            return;
        }
        let n = self.n_in;
        let n_out = self.n_out;
        debug_assert!(y.len() >= batch * n_out);
        for qx in qxs {
            debug_assert_eq!(qx.len, n);
        }
        let bytes = &self.data[self.off..self.off + n_out * n];
        // SAFETY: u8 and i8 have identical layout.
        let w: &[i8] = unsafe { std::slice::from_raw_parts(bytes.as_ptr() as *const i8, bytes.len()) };
        #[cfg(target_arch = "x86_64")]
        {
            if std::is_x86_feature_detected!("avx2") {
                // SAFETY: the CPU supports AVX2.
                unsafe {
                    mm_i8_avx2(w, n_out, n, qxs, &self.b, self.scale, y);
                }
                return;
            }
        }
        #[cfg(target_arch = "aarch64")]
        {
            mm_i8_neon(w, n_out, n, qxs, &self.b, self.scale, y);
            return;
        }
        #[allow(unreachable_code)]
        {
            let mut o0 = 0;
            while o0 < n_out {
                let o_end = (o0 + MM_ROW_TILE).min(n_out);
                for o in o0..o_end {
                    let row = &w[o * n..(o + 1) * n];
                    let bo = self.b[o];
                    for (bi, qx) in qxs.iter().enumerate() {
                        y[bi * n_out + o] = dot_i8_scalar(row, &qx.xq[..n]) as f32 * (qx.scale * self.scale) + bo;
                    }
                }
                o0 = o_end;
            }
        }
    }

    #[cfg(test)]
    #[inline]
    fn mv(&self, x: &[f32], y: &mut [f32]) {
        let qx = QuantInput::quantize(&x[..self.n_in]);
        self.mv_quant(&qx, y);
    }
}

struct LNorm {
    g: Vec<f32>,
    b: Vec<f32>,
}

impl LNorm {
    fn apply(&self, x: &[f32], y: &mut [f32]) {
        let n = self.g.len();
        let mu = x[..n].iter().sum::<f32>() / n as f32;
        let var = x[..n].iter().map(|v| (v - mu) * (v - mu)).sum::<f32>() / n as f32;
        let inv = 1.0 / (var + 1e-5).sqrt();
        for i in 0..n {
            y[i] = (x[i] - mu) * inv * self.g[i] + self.b[i];
        }
    }
}

fn erf(x: f32) -> f32 {
    let s = if x < 0.0 { -1.0 } else { 1.0 };
    let a = x.abs();
    let t = 1.0 / (1.0 + 0.3275911 * a);
    let y = 1.0 - (((((1.061_405_4 * t - 1.453_152_1) * t) + 1.421_413_8) * t - 0.284_496_72) * t + 0.254_829_6) * t * (-a * a).exp();
    s * y
}

const G_RANGE: f32 = 8.0;
const G_RES: f32 = 64.0;

fn gelu_table() -> Vec<f32> {
    let n = (2.0 * G_RANGE * G_RES) as usize + 2;
    (0..n)
        .map(|i| {
            let x = i as f32 / G_RES - G_RANGE;
            0.5 * x * (1.0 + erf(x * 0.707_106_77))
        })
        .collect()
}

fn gelu_in_place(t: &[f32], a: &mut [f32]) {
    for v in a.iter_mut() {
        let x = *v;
        *v = if x >= G_RANGE {
            x
        } else if x <= -G_RANGE {
            0.0
        } else {
            let p = (x + G_RANGE) * G_RES;
            let i = p as usize;
            let f = p - i as f32;
            t[i] + (t[i + 1] - t[i]) * f
        };
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut s = [0f32; 4];
    for (ac, bc) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
        for k in 0..4 {
            s[k] += ac[k] * bc[k];
        }
    }
    let r = a.len() & !3;
    let mut t = (s[0] + s[1]) + (s[2] + s[3]);
    for i in r..a.len() {
        t += a[i] * b[i];
    }
    t
}

struct EncL {
    n1: LNorm,
    q: Lin,
    k: Lin,
    v: Lin,
    o: Lin,
    n2: LNorm,
    fa: Lin,
    fb: Lin,
}

struct DecL {
    n1: LNorm,
    sq: Lin,
    sk: Lin,
    sv: Lin,
    so: Lin,
    n2: LNorm,
    cq: Lin,
    ck: Lin,
    cv: Lin,
    co: Lin,
    n3: LNorm,
    fa: Lin,
    fb: Lin,
}

/// Encoder output for one source word: cross attention keys and values for each decoder layer.
pub struct Enc {
    pub ids: Vec<usize>,
    ck: Vec<Vec<f32>>,
    cv: Vec<Vec<f32>>,
}

/// Self attention cache of one decoding hypothesis.
#[derive(Clone)]
pub struct Dec {
    k: Vec<Vec<f32>>,
    v: Vec<Vec<f32>>,
}

impl Dec {
    fn copy_prefix_from(&mut self, src: &Dec, len: usize) {
        for (dst_k, src_k) in self.k.iter_mut().zip(&src.k) {
            dst_k[..len].copy_from_slice(&src_k[..len]);
        }
        for (dst_v, src_v) in self.v.iter_mut().zip(&src.v) {
            dst_v[..len].copy_from_slice(&src_v[..len]);
        }
    }
}

fn copy_dec_prefix(states: &mut [Dec], dst: usize, src: usize, len: usize) {
    debug_assert_ne!(dst, src);
    if dst < src {
        let (left, right) = states.split_at_mut(src);
        left[dst].copy_prefix_from(&right[0], len);
    } else {
        let (left, right) = states.split_at_mut(dst);
        right[0].copy_prefix_from(&left[src], len);
    }
}

/// Per thread temporaries.
#[cfg(test)]
pub struct Scratch {
    x: Vec<f32>,
    y: Vec<f32>,
    q: Vec<f32>,
    a: Vec<f32>,
    tmp: Vec<f32>,
    ff: Vec<f32>,
    sc: Vec<f32>,
    qx: QuantInput,
}

struct BatchScratch {
    x: Vec<f32>,
    y: Vec<f32>,
    q: Vec<f32>,
    k_tmp: Vec<f32>,
    v_tmp: Vec<f32>,
    a: Vec<f32>,
    ff: Vec<f32>,
    sc: Vec<f32>,
    qbuf: Vec<QuantInput>,
}

impl BatchScratch {
    fn new(max_batch: usize, d: usize, ff_dim: usize) -> Self {
        Self {
            x: vec![0.0; max_batch * d],
            y: vec![0.0; max_batch * d],
            q: vec![0.0; max_batch * d],
            k_tmp: vec![0.0; max_batch * d],
            v_tmp: vec![0.0; max_batch * d],
            a: vec![0.0; max_batch * d],
            ff: vec![0.0; max_batch * ff_dim],
            sc: vec![0.0; 128],
            qbuf: (0..max_batch).map(|_| QuantInput::empty()).collect(),
        }
    }
}

pub struct Seq2Seq {
    d: usize,
    heads: usize,
    n_tgt: usize,
    se: Vec<f32>,
    sp: Vec<f32>,
    te: Vec<f32>,
    tp: Vec<f32>,
    ne: LNorm,
    nd: LNorm,
    out: Lin,
    enc: Vec<EncL>,
    dec: Vec<DecL>,
    max_pos: usize,
    ff_dim: usize,
    gelu: Vec<f32>,
}

impl Seq2Seq {
    pub fn new(w: &Weights, d: usize, heads: usize, n_enc: usize, n_dec: usize, n_tgt: usize) -> Seq2Seq {
        let enc = (0..n_enc)
            .map(|l| {
                let p = format!("enc.{l}");
                EncL {
                    n1: w.norm(&format!("{p}.n1")),
                    q: w.lin(&format!("{p}.att.q")),
                    k: w.lin(&format!("{p}.att.k")),
                    v: w.lin(&format!("{p}.att.v")),
                    o: w.lin(&format!("{p}.att.o")),
                    n2: w.norm(&format!("{p}.n2")),
                    fa: w.lin(&format!("{p}.ff.a")),
                    fb: w.lin(&format!("{p}.ff.b")),
                }
            })
            .collect::<Vec<_>>();
        let dec = (0..n_dec)
            .map(|l| {
                let p = format!("dec.{l}");
                DecL {
                    n1: w.norm(&format!("{p}.n1")),
                    sq: w.lin(&format!("{p}.sa.q")),
                    sk: w.lin(&format!("{p}.sa.k")),
                    sv: w.lin(&format!("{p}.sa.v")),
                    so: w.lin(&format!("{p}.sa.o")),
                    n2: w.norm(&format!("{p}.n2")),
                    cq: w.lin(&format!("{p}.ca.q")),
                    ck: w.lin(&format!("{p}.ca.k")),
                    cv: w.lin(&format!("{p}.ca.v")),
                    co: w.lin(&format!("{p}.ca.o")),
                    n3: w.norm(&format!("{p}.n3")),
                    fa: w.lin(&format!("{p}.ff.a")),
                    fb: w.lin(&format!("{p}.ff.b")),
                }
            })
            .collect::<Vec<_>>();
        let tp = w.floats("tp.weight");
        let ff_dim = enc[0].fa.n_out;
        Seq2Seq {
            d,
            heads,
            n_tgt,
            se: w.floats("se.weight"),
            sp: w.floats("sp.weight"),
            te: w.floats("te.weight"),
            max_pos: tp.len() / d,
            tp,
            ne: w.norm("ne"),
            nd: w.norm("nd"),
            out: w.lin("out"),
            enc,
            dec,
            ff_dim,
            gelu: gelu_table(),
        }
    }

    #[cfg(test)]
    pub fn scratch(&self) -> Scratch {
        let d = self.d;
        Scratch {
            x: vec![0.0; d],
            y: vec![0.0; d],
            q: vec![0.0; d],
            a: vec![0.0; d],
            tmp: vec![0.0; d],
            ff: vec![0.0; self.ff_dim],
            sc: vec![0.0; 128],
            qx: QuantInput::empty(),
        }
    }

    pub fn new_dec(&self) -> Dec {
        self.new_dec_len(self.max_pos)
    }

    fn new_dec_len(&self, steps: usize) -> Dec {
        let n = steps * self.d;
        Dec { k: vec![vec![0.0; n]; self.dec.len()], v: vec![vec![0.0; n]; self.dec.len()] }
    }

    /// Single query multi head attention over `n` cached keys/values.
    fn attend(&self, q: &[f32], k: &[f32], v: &[f32], n: usize, out: &mut [f32], sc: &mut [f32]) {
        let (heads, d) = (self.heads, self.d);
        let dk = d / heads;
        let scale = 1.0 / (dk as f32).sqrt();
        for h in 0..heads {
            let ho = h * dk;
            let qh = &q[ho..ho + dk];
            let mut mx = f32::MIN;
            for j in 0..n {
                let s = dot(qh, &k[j * d + ho..j * d + ho + dk]) * scale;
                sc[j] = s;
                if s > mx {
                    mx = s;
                }
            }
            let mut z = 0.0;
            for s in sc.iter_mut().take(n) {
                *s = (*s - mx).exp();
                z += *s;
            }
            let inv = 1.0 / z;
            let o = &mut out[ho..ho + dk];
            o.fill(0.0);
            for j in 0..n {
                let p = sc[j] * inv;
                let vv = &v[j * d + ho..j * d + ho + dk];
                for i in 0..dk {
                    o[i] += p * vv[i];
                }
            }
        }
    }

    pub fn encode(&self, src: &[usize]) -> Enc {
        let d = self.d;
        let s = src.len();
        let sqrt_d = (d as f32).sqrt();
        let mut x = vec![0f32; s * d];
        for i in 0..s {
            for j in 0..d {
                x[i * d + j] = self.se[src[i] * d + j] * sqrt_d + self.sp[i * d + j];
            }
        }
        let mut y = vec![0f32; s * d];
        let (mut q, mut k, mut v, mut a) = (vec![0f32; s * d], vec![0f32; s * d], vec![0f32; s * d], vec![0f32; s * d]);
        let mut ff = vec![0f32; s * self.ff_dim];
        let mut sc = vec![0f32; s.max(1)];
        let mut qbuf: Vec<QuantInput> = (0..s).map(|_| QuantInput::empty()).collect();
        for l in &self.enc {
            for (i, qi) in qbuf.iter_mut().enumerate().take(s) {
                let r = i * d..(i + 1) * d;
                l.n1.apply(&x[r.clone()], &mut y[r.clone()]);
                qi.quantize_into(&y[r]);
            }
            l.q.mm_quant(&qbuf, &mut q);
            l.k.mm_quant(&qbuf, &mut k);
            l.v.mm_quant(&qbuf, &mut v);

            for (i, qi) in qbuf.iter_mut().enumerate().take(s) {
                let r = i * d..(i + 1) * d;
                self.attend(&q[r.clone()], &k, &v, s, &mut a[r.clone()], &mut sc);
                qi.quantize_into(&a[r]);
            }
            l.o.mm_quant(&qbuf, &mut y);
            for i in 0..s * d {
                x[i] += y[i];
            }

            for (i, qi) in qbuf.iter_mut().enumerate().take(s) {
                let r = i * d..(i + 1) * d;
                l.n2.apply(&x[r.clone()], &mut y[r.clone()]);
                qi.quantize_into(&y[r]);
            }
            l.fa.mm_quant(&qbuf, &mut ff);
            gelu_in_place(&self.gelu, &mut ff);
            for (i, qi) in qbuf.iter_mut().enumerate().take(s) {
                let rf = i * self.ff_dim..(i + 1) * self.ff_dim;
                qi.quantize_into(&ff[rf]);
            }
            l.fb.mm_quant(&qbuf, &mut y);
            for i in 0..s * d {
                x[i] += y[i];
            }
        }
        let mut mem = vec![0f32; s * d];
        for (i, qi) in qbuf.iter_mut().enumerate().take(s) {
            let r = i * d..(i + 1) * d;
            self.ne.apply(&x[r.clone()], &mut mem[r.clone()]);
            qi.quantize_into(&mem[r]);
        }
        let mut ck = vec![vec![0f32; s * d]; self.dec.len()];
        let mut cv = vec![vec![0f32; s * d]; self.dec.len()];
        for (li, l) in self.dec.iter().enumerate() {
            l.ck.mm_quant(&qbuf, &mut ck[li]);
            l.cv.mm_quant(&qbuf, &mut cv[li]);
        }
        Enc { ids: src.to_vec(), ck, cv }
    }

    /// Consumes `token` at position `pos` and writes log-probabilities over the target vocabulary into `out`.
    #[cfg(test)]
    pub fn step(&self, e: &Enc, st: &mut Dec, token: usize, pos: usize, r: &mut Scratch, out: &mut [f32]) {
        let d = self.d;
        let sqrt_d = (d as f32).sqrt();
        for j in 0..d {
            r.x[j] = self.te[token * d + j] * sqrt_d + self.tp[pos * d + j];
        }
        let s = e.ids.len();
        for (li, l) in self.dec.iter().enumerate() {
            l.n1.apply(&r.x, &mut r.y);
            r.qx.quantize_into(&r.y);
            l.sq.mv_quant(&r.qx, &mut r.q);
            l.sk.mv_quant(&r.qx, &mut st.k[li][pos * d..(pos + 1) * d]);
            l.sv.mv_quant(&r.qx, &mut st.v[li][pos * d..(pos + 1) * d]);
            self.attend(&r.q, &st.k[li], &st.v[li], pos + 1, &mut r.a, &mut r.sc);
            r.qx.quantize_into(&r.a);
            l.so.mv_quant(&r.qx, &mut r.tmp);
            for j in 0..d {
                r.x[j] += r.tmp[j];
            }
            l.n2.apply(&r.x, &mut r.y);
            r.qx.quantize_into(&r.y);
            l.cq.mv_quant(&r.qx, &mut r.q);
            self.attend(&r.q, &e.ck[li], &e.cv[li], s, &mut r.a, &mut r.sc);
            r.qx.quantize_into(&r.a);
            l.co.mv_quant(&r.qx, &mut r.tmp);
            for j in 0..d {
                r.x[j] += r.tmp[j];
            }
            l.n3.apply(&r.x, &mut r.y);
            r.qx.quantize_into(&r.y);
            l.fa.mv_quant(&r.qx, &mut r.ff);
            gelu_in_place(&self.gelu, &mut r.ff);
            r.qx.quantize_into(&r.ff);
            l.fb.mv_quant(&r.qx, &mut r.tmp);
            for j in 0..d {
                r.x[j] += r.tmp[j];
            }
        }
        self.nd.apply(&r.x, &mut r.y);
        r.qx.quantize_into(&r.y);
        self.out.mv_quant(&r.qx, out);
        let mx = out[..self.n_tgt].iter().cloned().fold(f32::MIN, f32::max);
        let z: f32 = out[..self.n_tgt].iter().map(|v| (v - mx).exp()).sum();
        let lz = mx + z.ln();
        for v in out[..self.n_tgt].iter_mut() {
            *v -= lz;
        }
    }

    /// Teacher forced log P(candidate | source) for every token sequence `[BOS, c1..cn, EOS]`.
    /// Sequences that share a prefix reuse the decoder state and are scored level-by-level in batches.
    pub fn score(&self, e: &Enc, seqs: &[Vec<usize>]) -> Vec<f32> {
        let mut res = vec![-1e9f32; seqs.len()];
        let mut order: Vec<usize> = (0..seqs.len())
            .filter(|&i| seqs[i].len() >= 2 && seqs[i].len() <= self.max_pos)
            .collect();
        if order.is_empty() {
            return res;
        }
        order.sort_by(|&a, &b| {
            let sa = &seqs[a];
            let sb = &seqs[b];
            sa[..sa.len() - 1].cmp(&sb[..sb.len() - 1])
        });

        let max_len = order.iter().map(|&i| seqs[i].len()).max().unwrap();
        let mut level_counts = vec![0usize; max_len - 1];
        let mut prev_in: &[usize] = &[];
        for &ci in &order {
            let curr_in = &seqs[ci][..seqs[ci].len() - 1];
            let lcp = prev_in.iter().zip(curr_in).take_while(|(a, b)| a == b).count();
            for count in &mut level_counts[lcp..curr_in.len()] {
                *count += 1;
            }
            prev_in = curr_in;
        }
        let max_batch = level_counts.into_iter().max().unwrap_or(0);
        if max_batch == 0 {
            return res;
        }

        #[derive(Clone, Copy)]
        struct ActiveSeq {
            seq_idx: usize,
            state_idx: usize,
            score: f32,
        }

        let d = self.d;
        let out_stride = self.out.n_out;
        let mut r = BatchScratch::new(max_batch, d, self.ff_dim);
        let mut outs = vec![0.0f32; max_batch * out_stride.max(self.n_tgt)];
        let mut states: Vec<Dec> = Vec::with_capacity(max_batch);
        let mut free_slots: Vec<usize> = Vec::with_capacity(max_batch);

        let mut active_seqs: Vec<ActiveSeq> = order
            .into_iter()
            .map(|seq_idx| ActiveSeq { seq_idx, state_idx: 0, score: 0.0 })
            .collect();
        let mut next_active: Vec<ActiveSeq> = Vec::with_capacity(active_seqs.len());
        let mut batch_states: Vec<usize> = Vec::with_capacity(max_batch);
        let mut batch_tokens: Vec<usize> = Vec::with_capacity(max_batch);
        let mut node_ranges: Vec<(usize, usize)> = Vec::with_capacity(max_batch);

        let steps = max_len - 1;
        for pos in 0..steps {
            if active_seqs.is_empty() {
                break;
            }
            batch_states.clear();
            batch_tokens.clear();
            node_ranges.clear();

            let prefix_len = pos * d;
            let mut prev_parent: Option<usize> = None;
            let mut prev_tok: usize = 0;
            let mut cur_slot: usize = 0;

            for i in 0..active_seqs.len() {
                let parent = active_seqs[i].state_idx;
                let tok = seqs[active_seqs[i].seq_idx][pos];
                let same_parent = prev_parent == Some(parent);
                if same_parent && tok == prev_tok {
                    active_seqs[i].state_idx = cur_slot;
                    node_ranges.last_mut().unwrap().1 = i + 1;
                    continue;
                }

                let slot = if pos == 0 {
                    let s = states.len();
                    states.push(self.new_dec_len(steps));
                    s
                } else if !same_parent {
                    parent
                } else {
                    let s = free_slots.pop().unwrap_or_else(|| {
                        states.push(self.new_dec_len(steps));
                        states.len() - 1
                    });
                    copy_dec_prefix(&mut states, s, parent, prefix_len);
                    s
                };

                active_seqs[i].state_idx = slot;
                batch_states.push(slot);
                batch_tokens.push(tok);
                node_ranges.push((i, i + 1));
                prev_parent = Some(parent);
                prev_tok = tok;
                cur_slot = slot;
            }

            self.step_batch(e, &mut states, &batch_states, &batch_tokens, pos, &mut r, &mut outs);

            next_active.clear();
            for (bi, &(start, end)) in node_ranges.iter().enumerate() {
                let slot = batch_states[bi];
                let row_off = bi * out_stride;
                let mut has_survivor = false;
                for item in &mut active_seqs[start..end] {
                    let seq = &seqs[item.seq_idx];
                    item.score += outs[row_off + seq[pos + 1]];
                    if pos + 2 == seq.len() {
                        res[item.seq_idx] = item.score;
                    } else {
                        has_survivor = true;
                        next_active.push(*item);
                    }
                }
                if !has_survivor {
                    free_slots.push(slot);
                }
            }
            std::mem::swap(&mut active_seqs, &mut next_active);
        }

        res
    }

    /// Advances `active.len()` beam hypotheses together at position `pos`, writing log-probabilities
    /// for each active hypothesis into contiguous rows of `outs` (stride `self.out.n_out`).
    #[allow(clippy::too_many_arguments)]
    fn step_batch(
        &self,
        e: &Enc,
        states: &mut [Dec],
        active: &[usize],
        tokens: &[usize],
        pos: usize,
        r: &mut BatchScratch,
        outs: &mut [f32],
    ) {
        let batch = active.len();
        if batch == 0 {
            return;
        }
        let d = self.d;
        let ff_dim = self.ff_dim;
        let sqrt_d = (d as f32).sqrt();
        let s = e.ids.len();
        let out_stride = self.out.n_out;
        let bd = batch * d;
        for (bi, &tok) in tokens.iter().enumerate().take(batch) {
            let base = bi * d;
            for j in 0..d {
                r.x[base + j] = self.te[tok * d + j] * sqrt_d + self.tp[pos * d + j];
            }
        }
        let kv_range = pos * d..(pos + 1) * d;
        for (li, l) in self.dec.iter().enumerate() {
            for bi in 0..batch {
                let sl = bi * d..(bi + 1) * d;
                l.n1.apply(&r.x[sl.clone()], &mut r.y[sl.clone()]);
                r.qbuf[bi].quantize_into(&r.y[sl]);
            }
            l.sq.mm_quant(&r.qbuf[..batch], &mut r.q[..bd]);
            l.sk.mm_quant(&r.qbuf[..batch], &mut r.k_tmp[..bd]);
            l.sv.mm_quant(&r.qbuf[..batch], &mut r.v_tmp[..bd]);

            for (bi, &b) in active.iter().enumerate() {
                let sl = bi * d..(bi + 1) * d;
                states[b].k[li][kv_range.clone()].copy_from_slice(&r.k_tmp[sl.clone()]);
                states[b].v[li][kv_range.clone()].copy_from_slice(&r.v_tmp[sl.clone()]);
                self.attend(&r.q[sl.clone()], &states[b].k[li], &states[b].v[li], pos + 1, &mut r.a[sl.clone()], &mut r.sc);
                r.qbuf[bi].quantize_into(&r.a[sl]);
            }
            l.so.mm_quant(&r.qbuf[..batch], &mut r.y[..bd]);
            for i in 0..bd {
                r.x[i] += r.y[i];
            }

            for bi in 0..batch {
                let sl = bi * d..(bi + 1) * d;
                l.n2.apply(&r.x[sl.clone()], &mut r.y[sl.clone()]);
                r.qbuf[bi].quantize_into(&r.y[sl]);
            }
            l.cq.mm_quant(&r.qbuf[..batch], &mut r.q[..bd]);

            for bi in 0..batch {
                let sl = bi * d..(bi + 1) * d;
                self.attend(&r.q[sl.clone()], &e.ck[li], &e.cv[li], s, &mut r.a[sl.clone()], &mut r.sc);
                r.qbuf[bi].quantize_into(&r.a[sl]);
            }
            l.co.mm_quant(&r.qbuf[..batch], &mut r.y[..bd]);
            for i in 0..bd {
                r.x[i] += r.y[i];
            }

            for bi in 0..batch {
                let sl = bi * d..(bi + 1) * d;
                l.n3.apply(&r.x[sl.clone()], &mut r.y[sl.clone()]);
                r.qbuf[bi].quantize_into(&r.y[sl]);
            }
            let bff = batch * ff_dim;
            l.fa.mm_quant(&r.qbuf[..batch], &mut r.ff[..bff]);
            gelu_in_place(&self.gelu, &mut r.ff[..bff]);

            for bi in 0..batch {
                let sl = bi * ff_dim..(bi + 1) * ff_dim;
                r.qbuf[bi].quantize_into(&r.ff[sl]);
            }
            l.fb.mm_quant(&r.qbuf[..batch], &mut r.y[..bd]);
            for i in 0..bd {
                r.x[i] += r.y[i];
            }
        }

        for bi in 0..batch {
            let sl = bi * d..(bi + 1) * d;
            self.nd.apply(&r.x[sl.clone()], &mut r.y[sl.clone()]);
            r.qbuf[bi].quantize_into(&r.y[sl]);
        }
        self.out.mm_quant(&r.qbuf[..batch], &mut outs[..batch * out_stride]);
        for bi in 0..batch {
            let out = &mut outs[bi * out_stride..bi * out_stride + self.n_tgt];
            let mx = out.iter().cloned().fold(f32::MIN, f32::max);
            let z: f32 = out.iter().map(|v| (v - mx).exp()).sum();
            let lz = mx + z.ln();
            for v in out.iter_mut() {
                *v -= lz;
            }
        }
    }

    /// Score-margin threshold (in log-prob units) below the leading hypothesis at which
    /// unfinished beams are pruned. Finished beams are always retained for top-k ranking.
    pub(crate) const BEAM_PRUNE_MARGIN: f32 = 4.0;

    /// Beam search. Returns `(token ids without BOS/EOS, log-prob)` best first.
    pub fn beam(&self, e: &Enc, k: usize) -> Vec<(Vec<usize>, f32)> {
        self.beam_with_margin(e, k, Self::BEAM_PRUNE_MARGIN)
    }

    pub(crate) fn beam_with_margin(&self, e: &Enc, k: usize, margin: f32) -> Vec<(Vec<usize>, f32)> {
        if k == 0 {
            return Vec::new();
        }
        let v = self.n_tgt;
        let out_stride = self.out.n_out;
        let max_steps = 34.min(self.max_pos - 1);
        let mut r = BatchScratch::new(k, self.d, self.ff_dim);
        let mut cur: Vec<Dec> = (0..k).map(|_| self.new_dec()).collect();
        let mut nxt: Vec<Dec> = (0..k).map(|_| self.new_dec()).collect();
        let mut ys: Vec<Vec<usize>> = (0..k)
            .map(|_| {
                let mut seq = Vec::with_capacity(max_steps + 1);
                seq.push(1);
                seq
            })
            .collect();
        let mut nys: Vec<Vec<usize>> = (0..k).map(|_| Vec::with_capacity(max_steps + 1)).collect();
        let mut sc: Vec<f32> = (0..k).map(|i| if i == 0 { 0.0 } else { -1e9 }).collect();
        let mut nsc: Vec<f32> = vec![-1e9; k];
        let mut fin = vec![false; k];
        let mut nfin = vec![false; k];
        let mut lps = vec![0f32; k * out_stride.max(v)];
        let mut active: Vec<usize> = Vec::with_capacity(k);
        let mut tokens: Vec<usize> = Vec::with_capacity(k);
        let mut cand: Vec<(f32, usize, usize)> = Vec::with_capacity(k * v);
        let cmp = |a: &(f32, usize, usize), b: &(f32, usize, usize)| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then((a.1 * v + a.2).cmp(&(b.1 * v + b.2)))
        };
        for _ in 0..max_steps {
            let l = ys[0].len();
            let pos = l - 1;
            let prefix_len = (pos + 1) * self.d;
            cand.clear();
            active.clear();
            tokens.clear();
            let best_sc = sc[..k].iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let min_sc = (best_sc - margin).max(-5e8);
            for b in 0..k {
                if fin[b] {
                    cand.push((sc[b], b, 0));
                    continue;
                }
                if sc[b] < min_sc {
                    continue;
                }
                active.push(b);
                tokens.push(ys[b][pos]);
            }
            if !active.is_empty() {
                self.step_batch(e, &mut cur, &active, &tokens, pos, &mut r, &mut lps);
                for (bi, &b) in active.iter().enumerate() {
                    let lp = &lps[bi * out_stride..bi * out_stride + v];
                    for (t, &lp_t) in lp.iter().enumerate().take(v).skip(2) {
                        cand.push((sc[b] + lp_t, b, t));
                    }
                }
            }
            if cand.is_empty() {
                break;
            }
            let n = k.min(cand.len());
            if cand.len() > n {
                cand.select_nth_unstable_by(n - 1, cmp);
            }
            cand[..n].sort_by(cmp);
            for (new_b, &(s, b, t)) in cand[..n].iter().enumerate() {
                nys[new_b].clear();
                nys[new_b].extend_from_slice(&ys[b]);
                nys[new_b].push(t);
                let is_fin = fin[b] || t == 2;
                if !is_fin {
                    nxt[new_b].copy_prefix_from(&cur[b], prefix_len);
                }
                nfin[new_b] = is_fin;
                nsc[new_b] = s;
            }
            for new_b in n..k {
                nys[new_b].clear();
                nys[new_b].extend_from_slice(&ys[0]);
                nys[new_b].push(0);
                nfin[new_b] = true;
                nsc[new_b] = -1e9;
            }
            std::mem::swap(&mut ys, &mut nys);
            std::mem::swap(&mut cur, &mut nxt);
            std::mem::swap(&mut fin, &mut nfin);
            std::mem::swap(&mut sc, &mut nsc);
            if fin.iter().all(|&f| f) {
                break;
            }
        }
        let mut out: Vec<(Vec<usize>, f32)> = Vec::new();
        for b in 0..k {
            let mut w = Vec::new();
            for &t in ys[b].iter().skip(1) {
                if t == 0 || t == 2 {
                    break;
                }
                w.push(t);
            }
            if !w.is_empty() && sc[b] > -1e8 && !out.iter().any(|(x, _)| *x == w) {
                out.push((w, sc[b]));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simd_dot_matches_scalar() {
        let mut seed = 12345u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 24) as u8
        };
        for n in [7usize, 32, 48, 256, 768] {
            let w: Vec<i8> = (0..n).map(|_| next() as i8).collect();
            let x: Vec<i8> = (0..n).map(|_| (next() as i8).max(-127)).collect();
            assert_eq!(dot_i8(&w, &x), dot_i8_scalar(&w, &x), "n={n}");
        }
    }

    #[test]
    fn dot_matches_scalar() {
        for n in [0usize, 3, 4, 7] {
            let a: Vec<f32> = (0..n).map(|i| (i as f32) * 0.75 - 1.5).collect();
            let b: Vec<f32> = (0..n).map(|i| (i as f32) * -0.5 + 2.25).collect();
            let expected: f32 = a.iter().zip(&b).map(|(x, y)| x * y).sum();
            let got = dot(&a, &b);
            assert!((got - expected).abs() < 1e-6, "n={n}: got={got}, expected={expected}");
        }
    }

    struct Rng(u32);

    impl Rng {
        fn next_u8(&mut self) -> u8 {
            self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
            (self.0 >> 24) as u8
        }

        fn next_f32(&mut self, amp: f32) -> f32 {
            ((self.next_u8() as f32 / 255.0) * 2.0 - 1.0) * amp
        }

        fn mk_lin(&mut self, n_out: usize, n_in: usize, scale: f32) -> Lin {
            let data = Arc::new((0..n_out * n_in).map(|_| self.next_u8()).collect::<Vec<u8>>());
            let b = (0..n_out).map(|_| self.next_f32(0.1)).collect::<Vec<f32>>();
            Lin { data, off: 0, scale, n_out, n_in, b }
        }

        fn mk_norm(&mut self, d: usize) -> LNorm {
            LNorm {
                g: (0..d).map(|_| 1.0 + self.next_f32(0.05)).collect(),
                b: (0..d).map(|_| self.next_f32(0.05)).collect(),
            }
        }
    }

    #[test]
    fn mv_quant_matches_mv() {
        let mut rng = Rng(987654321);
        for (n_out, n_in) in [(7usize, 7usize), (32, 32), (64, 48), (128, 256), (64, 768)] {
            let data = Arc::new((0..n_out * n_in).map(|_| rng.next_u8()).collect::<Vec<u8>>());
            let b = (0..n_out).map(|_| rng.next_f32(2.0)).collect::<Vec<f32>>();
            let lin = Lin { data, off: 0, scale: 0.03125, n_out, n_in, b };

            for all_zero in [false, true] {
                let x = if all_zero { vec![0.0f32; n_in] } else { (0..n_in).map(|_| rng.next_f32(2.0)).collect() };
                let mut y_mv = vec![0.0f32; n_out];
                let mut y_quant = vec![0.0f32; n_out];
                lin.mv(&x, &mut y_mv);
                let qx = QuantInput::quantize(&x);
                lin.mv_quant(&qx, &mut y_quant);
                for o in 0..n_out {
                    assert_eq!(
                        y_quant[o].to_bits(),
                        y_mv[o].to_bits(),
                        "n_out={n_out}, n_in={n_in}, all_zero={all_zero}, o={o}: mv_quant={} vs mv={}",
                        y_quant[o],
                        y_mv[o]
                    );
                }
            }
        }
    }

    #[test]
    fn beam_matches_deterministic_golden() {
        let d = 8usize;
        let heads = 2usize;
        let n_tgt = 6usize;
        let max_pos = 12usize;
        let ff_dim = 16usize;
        let mut rng = Rng(42);

        let enc_l = EncL {
            n1: rng.mk_norm(d),
            q: rng.mk_lin(d, d, 0.01),
            k: rng.mk_lin(d, d, 0.01),
            v: rng.mk_lin(d, d, 0.01),
            o: rng.mk_lin(d, d, 0.01),
            n2: rng.mk_norm(d),
            fa: rng.mk_lin(ff_dim, d, 0.01),
            fb: rng.mk_lin(d, ff_dim, 0.01),
        };
        let mut dec = Vec::new();
        for _ in 0..2 {
            dec.push(DecL {
                n1: rng.mk_norm(d),
                sq: rng.mk_lin(d, d, 0.01),
                sk: rng.mk_lin(d, d, 0.01),
                sv: rng.mk_lin(d, d, 0.01),
                so: rng.mk_lin(d, d, 0.01),
                n2: rng.mk_norm(d),
                cq: rng.mk_lin(d, d, 0.01),
                ck: rng.mk_lin(d, d, 0.01),
                cv: rng.mk_lin(d, d, 0.01),
                co: rng.mk_lin(d, d, 0.01),
                n3: rng.mk_norm(d),
                fa: rng.mk_lin(ff_dim, d, 0.01),
                fb: rng.mk_lin(d, ff_dim, 0.01),
            });
        }

        let mut out_lin = rng.mk_lin(n_tgt, d, 0.02);
        // Bias token 2 (EOS) higher so beams terminate cleanly within max_pos.
        out_lin.b[2] = 1.2;
        out_lin.b[3] = 0.9;
        out_lin.b[4] = 0.7;
        out_lin.b[5] = 0.5;

        let model = Seq2Seq {
            d,
            heads,
            n_tgt,
            se: (0..8 * d).map(|_| rng.next_f32(0.2)).collect(),
            sp: (0..max_pos * d).map(|_| rng.next_f32(0.1)).collect(),
            te: (0..n_tgt * d).map(|_| rng.next_f32(0.2)).collect(),
            tp: (0..max_pos * d).map(|_| rng.next_f32(0.1)).collect(),
            ne: rng.mk_norm(d),
            nd: rng.mk_norm(d),
            out: out_lin,
            enc: vec![enc_l],
            dec,
            max_pos,
            ff_dim,
            gelu: gelu_table(),
        };

        let enc = model.encode(&[1, 3, 5, 2]);
        assert!(model.beam(&enc, 0).is_empty());

        let k = 4;
        let got = model.beam(&enc, k);
        assert!(!got.is_empty());

        // Verify every beam hypothesis score matches teacher-forced Seq2Seq::score
        // (proving KV prefix copies across steps and layers are exact and no
        // unfinished prefix leaked without EOS when shorter than max_steps).
        let max_steps = 34.min(max_pos - 1);
        let verify_teacher_forced = |hyps: &[(Vec<usize>, f32)], label: &str| {
            assert!(!hyps.is_empty(), "{label}: expected at least one hypothesis");
            let seqs: Vec<Vec<usize>> = hyps
                .iter()
                .map(|(toks, _)| {
                    let mut full = Vec::with_capacity(toks.len() + 2);
                    full.push(1);
                    full.extend_from_slice(toks);
                    if toks.len() < max_steps {
                        full.push(2);
                    }
                    full
                })
                .collect();
            let scored = model.score(&enc, &seqs);
            for ((toks, beam_lp), &tf_lp) in hyps.iter().zip(&scored) {
                assert!(
                    (beam_lp - tf_lp).abs() < 1e-5,
                    "{label} toks={toks:?}: beam_lp={beam_lp} != teacher_forced={tf_lp}"
                );
            }
        };
        verify_teacher_forced(&got, "default_margin");

        // Verify aggressive score-margin pruning also matches teacher-forced scores,
        // never leaks unfinished prefixes, and preserves the unpruned top-1 winner.
        let unpruned = model.beam_with_margin(&enc, k, f32::INFINITY);
        verify_teacher_forced(&unpruned, "unpruned");
        assert_eq!(got[0].0, unpruned[0].0, "default margin should preserve top-1");

        for margin in [0.5f32, 1.5, 4.0] {
            let pruned = model.beam_with_margin(&enc, k, margin);
            verify_teacher_forced(&pruned, &format!("margin={margin}"));
            assert!(pruned.len() <= k);
        }

        // Verify deterministic golden outputs across repeated runs.
        let got2 = model.beam(&enc, k);
        assert_eq!(got.len(), got2.len());
        for ((t1, s1), (t2, s2)) in got.iter().zip(&got2) {
            assert_eq!(t1, t2);
            assert_eq!(s1.to_bits(), s2.to_bits());
        }
    }

    #[test]
    fn mv_and_mm_quant_match_scalar_reference() {
        let mut rng = Rng(0x1234_5678);
        let dims = [7usize, 32, 48, 79, 256, 768];
        let batches = [1usize, 2, 5, 16];
        for &n_out in &dims {
            for &n_in in &dims {
                // Keep test runtime fast while covering all combinations of aligned/unaligned dims.
                if n_out == 768 && n_in == 768 {
                    continue;
                }
                let mut raw: Vec<u8> = (0..n_out * n_in).map(|_| rng.next_u8()).collect();
                // Force edge-case weight -128i8 (0x80) into the first row to verify no saturation.
                if !raw.is_empty() {
                    raw[0] = 0x80;
                }
                let b: Vec<f32> = (0..n_out).map(|_| rng.next_f32(1.5)).collect();
                let lin = Lin { data: Arc::new(raw), off: 0, scale: 0.025, n_out, n_in, b };
                let w: &[i8] = unsafe { std::slice::from_raw_parts(lin.data.as_ptr() as *const i8, lin.data.len()) };

                for &batch in &batches {
                    let qxs: Vec<QuantInput> = (0..batch)
                        .map(|bi| {
                            if bi == 0 && batch > 1 {
                                QuantInput::quantize(&vec![0.0f32; n_in])
                            } else {
                                let x: Vec<f32> = (0..n_in).map(|_| rng.next_f32(2.0)).collect();
                                QuantInput::quantize(&x)
                            }
                        })
                        .collect();

                    let mut y_mm = vec![0.0f32; batch * n_out];
                    lin.mm_quant(&qxs, &mut y_mm);

                    let mut y_mv = vec![0.0f32; n_out];
                    for (bi, qx) in qxs.iter().enumerate() {
                        lin.mv_quant(qx, &mut y_mv);
                        let k = qx.scale * lin.scale;
                        for o in 0..n_out {
                            let expected = dot_i8_scalar(&w[o * n_in..(o + 1) * n_in], &qx.xq[..n_in]) as f32 * k + lin.b[o];
                            assert_eq!(
                                y_mv[o].to_bits(),
                                expected.to_bits(),
                                "mv_quant mismatch: n_out={n_out} n_in={n_in} bi={bi} o={o}: got={} expected={expected}",
                                y_mv[o]
                            );
                            assert_eq!(
                                y_mm[bi * n_out + o].to_bits(),
                                expected.to_bits(),
                                "mm_quant mismatch: n_out={n_out} n_in={n_in} batch={batch} bi={bi} o={o}: got={} expected={expected}",
                                y_mm[bi * n_out + o]
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn quantize_matches_scalar() {
        let mut rng = Rng(0xDEAD_BEEF);
        for n in [7usize, 31, 32, 33, 48, 79, 256, 768] {
            let mut x: Vec<f32> = (0..n).map(|_| rng.next_f32(3.0)).collect();
            if n >= 8 {
                // Inject exact halfway and boundary values relative to max=127.0.
                x[0] = 127.0;
                x[1] = -127.0;
                x[2] = 0.5;
                x[3] = -0.5;
                x[4] = 1.5;
                x[5] = -1.5;
                x[6] = 64.5;
                x[7] = 0.0;
            }
            let mx = x.iter().fold(0f32, |m, v| m.max(v.abs()));
            let scale = if mx > 0.0 { mx / 127.0 } else { 1.0 };
            let inv = 1.0 / scale;
            let expected: Vec<i8> = x.iter().map(|&v| (v * inv).round().clamp(-127.0, 127.0) as i8).collect();
            let q = QuantInput::quantize(&x);
            assert_eq!(q.len, n);
            assert_eq!(q.scale.to_bits(), scale.to_bits(), "n={n}");
            assert_eq!(&q.xq[..n], expected.as_slice(), "n={n}");
        }
    }

    #[test]
    fn step_batch_matches_single_step() {
        let d = 32usize;
        let heads = 4usize;
        let n_tgt = 11usize;
        let max_pos = 10usize;
        let ff_dim = 48usize;
        let mut rng = Rng(2026);

        let enc_l = EncL {
            n1: rng.mk_norm(d),
            q: rng.mk_lin(d, d, 0.01),
            k: rng.mk_lin(d, d, 0.01),
            v: rng.mk_lin(d, d, 0.01),
            o: rng.mk_lin(d, d, 0.01),
            n2: rng.mk_norm(d),
            fa: rng.mk_lin(ff_dim, d, 0.01),
            fb: rng.mk_lin(d, ff_dim, 0.01),
        };
        let dec = (0..2)
            .map(|_| DecL {
                n1: rng.mk_norm(d),
                sq: rng.mk_lin(d, d, 0.01),
                sk: rng.mk_lin(d, d, 0.01),
                sv: rng.mk_lin(d, d, 0.01),
                so: rng.mk_lin(d, d, 0.01),
                n2: rng.mk_norm(d),
                cq: rng.mk_lin(d, d, 0.01),
                ck: rng.mk_lin(d, d, 0.01),
                cv: rng.mk_lin(d, d, 0.01),
                co: rng.mk_lin(d, d, 0.01),
                n3: rng.mk_norm(d),
                fa: rng.mk_lin(ff_dim, d, 0.01),
                fb: rng.mk_lin(d, ff_dim, 0.01),
            })
            .collect();

        let model = Seq2Seq {
            d,
            heads,
            n_tgt,
            se: (0..12 * d).map(|_| rng.next_f32(0.2)).collect(),
            sp: (0..max_pos * d).map(|_| rng.next_f32(0.1)).collect(),
            te: (0..n_tgt * d).map(|_| rng.next_f32(0.2)).collect(),
            tp: (0..max_pos * d).map(|_| rng.next_f32(0.1)).collect(),
            ne: rng.mk_norm(d),
            nd: rng.mk_norm(d),
            out: rng.mk_lin(n_tgt, d, 0.02),
            enc: vec![enc_l],
            dec,
            max_pos,
            ff_dim,
            gelu: gelu_table(),
        };

        let enc = model.encode(&[1, 4, 7, 2]);
        let k = 5;
        let mut single_states: Vec<Dec> = (0..k).map(|_| model.new_dec()).collect();
        let mut batch_states: Vec<Dec> = (0..k).map(|_| model.new_dec()).collect();
        let mut single_scratch = model.scratch();
        let mut batch_scratch = BatchScratch::new(k, d, ff_dim);
        let mut single_lp = vec![0.0f32; n_tgt];
        let mut batch_lps = vec![0.0f32; k * n_tgt];

        let steps = [
            (vec![0, 1, 2, 3, 4], vec![1, 1, 1, 1, 1]),
            (vec![0, 2, 4], vec![3, 5, 7]),
            (vec![0, 1, 2, 3, 4], vec![4, 6, 8, 9, 10]),
        ];
        for (pos, (active, tokens)) in steps.iter().enumerate() {
            model.step_batch(&enc, &mut batch_states, active, tokens, pos, &mut batch_scratch, &mut batch_lps);
            for (bi, (&b, &tok)) in active.iter().zip(tokens).enumerate() {
                model.step(&enc, &mut single_states[b], tok, pos, &mut single_scratch, &mut single_lp);
                for t in 0..n_tgt {
                    assert!(
                        (batch_lps[bi * n_tgt + t] - single_lp[t]).abs() < 1e-6,
                        "pos={pos} b={b} t={t}: batch={} single={}",
                        batch_lps[bi * n_tgt + t],
                        single_lp[t]
                    );
                }
            }
        }
    }

    #[test]
    fn score_batched_matches_single_step() {
        let d = 32usize;
        let heads = 4usize;
        let n_tgt = 11usize;
        let max_pos = 8usize;
        let ff_dim = 48usize;
        let mut rng = Rng(2027);

        let enc_l = EncL {
            n1: rng.mk_norm(d),
            q: rng.mk_lin(d, d, 0.01),
            k: rng.mk_lin(d, d, 0.01),
            v: rng.mk_lin(d, d, 0.01),
            o: rng.mk_lin(d, d, 0.01),
            n2: rng.mk_norm(d),
            fa: rng.mk_lin(ff_dim, d, 0.01),
            fb: rng.mk_lin(d, ff_dim, 0.01),
        };
        let dec = (0..2)
            .map(|_| DecL {
                n1: rng.mk_norm(d),
                sq: rng.mk_lin(d, d, 0.01),
                sk: rng.mk_lin(d, d, 0.01),
                sv: rng.mk_lin(d, d, 0.01),
                so: rng.mk_lin(d, d, 0.01),
                n2: rng.mk_norm(d),
                cq: rng.mk_lin(d, d, 0.01),
                ck: rng.mk_lin(d, d, 0.01),
                cv: rng.mk_lin(d, d, 0.01),
                co: rng.mk_lin(d, d, 0.01),
                n3: rng.mk_norm(d),
                fa: rng.mk_lin(ff_dim, d, 0.01),
                fb: rng.mk_lin(d, ff_dim, 0.01),
            })
            .collect();

        let model = Seq2Seq {
            d,
            heads,
            n_tgt,
            se: (0..12 * d).map(|_| rng.next_f32(0.2)).collect(),
            sp: (0..max_pos * d).map(|_| rng.next_f32(0.1)).collect(),
            te: (0..n_tgt * d).map(|_| rng.next_f32(0.2)).collect(),
            tp: (0..max_pos * d).map(|_| rng.next_f32(0.1)).collect(),
            ne: rng.mk_norm(d),
            nd: rng.mk_norm(d),
            out: rng.mk_lin(n_tgt, d, 0.02),
            enc: vec![enc_l],
            dec,
            max_pos,
            ff_dim,
            gelu: gelu_table(),
        };

        let reference_score = |enc: &Enc, seqs: &[Vec<usize>]| -> Vec<f32> {
            let mut r = model.scratch();
            let mut lp = vec![0.0f32; model.n_tgt.max(model.out.n_out)];
            seqs.iter()
                .map(|t| {
                    if t.len() < 2 || t.len() > model.max_pos {
                        return -1e9f32;
                    }
                    let mut st = model.new_dec();
                    let mut s = 0.0f32;
                    for j in 0..t.len() - 1 {
                        model.step(enc, &mut st, t[j], j, &mut r, &mut lp);
                        s += lp[t[j + 1]];
                    }
                    s
                })
                .collect()
        };

        let enc = model.encode(&[1, 5, 3, 2]);

        // Empty and all-invalid inputs
        assert!(model.score(&enc, &[]).is_empty());
        let all_invalid = vec![vec![], vec![1], vec![1, 3, 4, 5, 6, 7, 8, 9, 2]];
        assert_eq!(model.score(&enc, &all_invalid), vec![-1e9f32; 3]);

        // Single-sequence input
        let single = vec![vec![1, 3, 5, 7, 2]];
        let got_single = model.score(&enc, &single);
        let want_single = reference_score(&enc, &single);
        assert!(
            (got_single[0] - want_single[0]).abs() < 1e-5,
            "single: got={} want={}",
            got_single[0],
            want_single[0]
        );

        // Shared prefixes, deep branching trees, duplicates, prefix-of-another,
        // different start tokens, min/max valid lengths, and invalid lengths mixed in.
        let mixed = vec![
            vec![1, 3, 5, 2],                // shared prefix [1, 3]
            vec![1, 3, 6, 8, 2],             // branches at pos=2, longer
            vec![1, 3, 5, 2],                // exact duplicate
            vec![1, 3, 2],                   // prefix of [1, 3, 2, 9, 2] and shorter sibling
            vec![1, 3, 2, 9, 2],             // extends [1, 3, 2]
            vec![1, 4, 7, 2],                // branches at pos=1
            vec![1, 4, 8, 9, 10, 6, 5, 2],   // exact max_pos (=8)
            vec![1, 4, 8, 9, 10, 6, 5, 3, 2],// exceeds max_pos (=9) -> invalid
            vec![1, 2],                      // minimum valid length (=2)
            vec![1],                         // invalid (< 2)
            vec![],                          // invalid (empty)
            vec![3, 4, 5, 2],                // distinct start token at pos=0
            vec![3, 4, 6, 2],                // branches from distinct start token
            vec![1, 3, 6, 9, 2],             // branches at pos=3 after slot recycling
        ];

        let got = model.score(&enc, &mixed);
        let want = reference_score(&enc, &mixed);
        assert_eq!(got.len(), want.len());
        for (i, (&g, &w)) in got.iter().zip(&want).enumerate() {
            if w == -1e9f32 {
                assert_eq!(g, -1e9f32, "idx={i} should be invalid");
            } else {
                assert!(
                    (g - w).abs() < 1e-5,
                    "idx={i} seq={:?}: got={g} want={w} diff={}",
                    mixed[i],
                    (g - w).abs()
                );
            }
        }
        // Duplicate sequences must yield bit-identical scores
        assert_eq!(got[0].to_bits(), got[2].to_bits());
    }
}
