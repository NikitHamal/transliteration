//! Dependency free inference for the character level encoder/decoder transformer.
//!
//! Weights stay int8 in memory (about 6 MB) and are expanded on the fly inside the dot product, so the whole
//! model costs its file size in RAM. Activations are f32. The decoder keeps a key/value cache, which makes a
//! beam search or a teacher forced score cost one single-token step per character.

use std::collections::HashMap;
use std::mem::MaybeUninit;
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
unsafe fn mv_i8_avx2(w: &[i8], n: usize, xq: &[i8], b: &[f32], k: f32, y: &mut [f32]) {
    for (o, row) in w.chunks_exact(n).enumerate() {
        y[o] = dot_i8_avx2(row, xq) as f32 * k + b[o];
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

#[cfg(any(test, not(target_arch = "aarch64")))]
fn quantize_scalar(x: &[f32], dst: &mut [MaybeUninit<i8>]) -> f32 {
    let n = x.len();
    assert!(dst.len() >= n);
    let mx = x.iter().fold(0f32, |m, v| m.max(v.abs()));
    if mx <= 0.0 || mx.is_nan() {
        for q in &mut dst[..n] {
            q.write(0);
        }
        return 1.0;
    }
    let scale = mx / 127.0;
    let inv = 1.0 / scale;
    for (q, &v) in dst[..n].iter_mut().zip(x) {
        q.write((v * inv).clamp(-127.0, 127.0).round_ties_even() as i8);
    }
    scale
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn quantize_avx2(x: &[f32], dst: &mut [MaybeUninit<i8>]) -> f32 {
    use std::arch::x86_64::*;
    let n = x.len();
    assert!(dst.len() >= n);

    let abs_mask = _mm256_castsi256_ps(_mm256_set1_epi32(0x7fff_ffffu32 as i32));
    let mut vmax = _mm256_setzero_ps();
    let mut i = 0;
    while i + 8 <= n {
        // SAFETY: `i + 8 <= n == x.len()`, so the 8-float load is within `x`.
        let v = _mm256_loadu_ps(x.as_ptr().add(i));
        vmax = _mm256_max_ps(vmax, _mm256_and_ps(v, abs_mask));
        i += 8;
    }
    let lo = _mm256_castps256_ps128(vmax);
    let hi = _mm256_extractf128_ps(vmax, 1);
    let m = _mm_max_ps(lo, hi);
    let m = _mm_max_ps(m, _mm_movehl_ps(m, m));
    let m = _mm_max_ss(m, _mm_shuffle_ps(m, m, 0b01_01_01_01));
    let mut mx = _mm_cvtss_f32(m);
    while i < n {
        mx = mx.max(x[i].abs());
        i += 1;
    }

    if mx <= 0.0 || mx.is_nan() {
        // SAFETY: `dst.len() >= n`, so writing `n` zero bytes initializes `dst[..n]` to `0i8`.
        std::ptr::write_bytes(dst.as_mut_ptr(), 0, n);
        return 1.0;
    }

    let scale = mx / 127.0;
    let inv = 1.0 / scale;
    let vinv = _mm256_set1_ps(inv);
    let vmin = _mm256_set1_ps(-127.0);
    let vmax_c = _mm256_set1_ps(127.0);
    // Restores sequential order after in-lane `_mm256_packs_epi32` + `_mm256_packs_epi16`.
    let perm = _mm256_setr_epi32(0, 4, 1, 5, 2, 6, 3, 7);

    let mut i = 0;
    while i + 32 <= n {
        // SAFETY: `i + 32 <= n <= x.len()` and `dst.len() >= n`, so all four 8-float loads
        // and the 32-byte store stay within bounds.
        let v0 = _mm256_min_ps(_mm256_max_ps(_mm256_mul_ps(_mm256_loadu_ps(x.as_ptr().add(i)), vinv), vmin), vmax_c);
        let v1 = _mm256_min_ps(_mm256_max_ps(_mm256_mul_ps(_mm256_loadu_ps(x.as_ptr().add(i + 8)), vinv), vmin), vmax_c);
        let v2 = _mm256_min_ps(_mm256_max_ps(_mm256_mul_ps(_mm256_loadu_ps(x.as_ptr().add(i + 16)), vinv), vmin), vmax_c);
        let v3 = _mm256_min_ps(_mm256_max_ps(_mm256_mul_ps(_mm256_loadu_ps(x.as_ptr().add(i + 24)), vinv), vmin), vmax_c);

        let q0 = _mm256_cvtps_epi32(v0);
        let q1 = _mm256_cvtps_epi32(v1);
        let q2 = _mm256_cvtps_epi32(v2);
        let q3 = _mm256_cvtps_epi32(v3);

        let p01 = _mm256_packs_epi32(q0, q1);
        let p23 = _mm256_packs_epi32(q2, q3);
        let packed = _mm256_permutevar8x32_epi32(_mm256_packs_epi16(p01, p23), perm);
        _mm256_storeu_si256(dst.as_mut_ptr().add(i) as *mut __m256i, packed);
        i += 32;
    }
    while i < n {
        dst[i].write((x[i] * inv).clamp(-127.0, 127.0).round_ties_even() as i8);
        i += 1;
    }
    scale
}

#[cfg(target_arch = "aarch64")]
fn quantize_neon(x: &[f32], dst: &mut [MaybeUninit<i8>]) -> f32 {
    use std::arch::aarch64::*;
    let n = x.len();
    assert!(dst.len() >= n);

    // SAFETY: NEON is part of the aarch64 baseline; every load stays within `x[..n]`
    // and every store/write stays within `dst[..n]`.
    unsafe {
        let mut vmax = vdupq_n_f32(0.0);
        let mut i = 0;
        while i + 4 <= n {
            let v = vld1q_f32(x.as_ptr().add(i));
            vmax = vmaxq_f32(vmax, vabsq_f32(v));
            i += 4;
        }
        let mut mx = vmaxvq_f32(vmax);
        while i < n {
            mx = mx.max(x[i].abs());
            i += 1;
        }

        if mx <= 0.0 || mx.is_nan() {
            std::ptr::write_bytes(dst.as_mut_ptr(), 0, n);
            return 1.0;
        }

        let scale = mx / 127.0;
        let inv = 1.0 / scale;
        let vinv = vdupq_n_f32(inv);
        let vmin = vdupq_n_f32(-127.0);
        let vmax_c = vdupq_n_f32(127.0);

        let mut i = 0;
        while i + 16 <= n {
            let v0 = vminq_f32(vmaxq_f32(vmulq_f32(vld1q_f32(x.as_ptr().add(i)), vinv), vmin), vmax_c);
            let v1 = vminq_f32(vmaxq_f32(vmulq_f32(vld1q_f32(x.as_ptr().add(i + 4)), vinv), vmin), vmax_c);
            let v2 = vminq_f32(vmaxq_f32(vmulq_f32(vld1q_f32(x.as_ptr().add(i + 8)), vinv), vmin), vmax_c);
            let v3 = vminq_f32(vmaxq_f32(vmulq_f32(vld1q_f32(x.as_ptr().add(i + 12)), vinv), vmin), vmax_c);

            let q0 = vcvtnq_s32_f32(v0);
            let q1 = vcvtnq_s32_f32(v1);
            let q2 = vcvtnq_s32_f32(v2);
            let q3 = vcvtnq_s32_f32(v3);

            let p01 = vcombine_s16(vqmovn_s32(q0), vqmovn_s32(q1));
            let p23 = vcombine_s16(vqmovn_s32(q2), vqmovn_s32(q3));
            let packed = vcombine_s8(vqmovn_s16(p01), vqmovn_s16(p23));
            vst1q_s8(dst.as_mut_ptr().add(i) as *mut i8, packed);
            i += 16;
        }
        while i < n {
            dst[i].write((x[i] * inv).clamp(-127.0, 127.0).round_ties_even() as i8);
            i += 1;
        }
        scale
    }
}

struct QuantInput {
    xq: [MaybeUninit<i8>; MAX_IN],
    len: usize,
    scale: f32,
}

impl QuantInput {
    #[inline]
    fn as_slice(&self) -> &[i8] {
        // SAFETY: `QuantInput::quantize` enforces `self.len <= MAX_IN` and initializes
        // every element in `0..self.len`. `MaybeUninit<i8>` has the same layout as `i8`.
        unsafe { std::slice::from_raw_parts(self.xq.as_ptr() as *const i8, self.len) }
    }

    #[inline]
    fn quantize(x: &[f32]) -> Self {
        let n = x.len();
        assert!(n <= MAX_IN);
        let mut xq = [MaybeUninit::<i8>::uninit(); MAX_IN];
        let scale = {
            #[cfg(target_arch = "x86_64")]
            {
                if std::is_x86_feature_detected!("avx2") {
                    // SAFETY: `assert!(n <= MAX_IN)` ensures `xq[..n]` is in bounds and has
                    // length `n == x.len()`, and runtime feature detection confirmed AVX2.
                    unsafe { quantize_avx2(x, &mut xq[..n]) }
                } else {
                    quantize_scalar(x, &mut xq[..n])
                }
            }
            #[cfg(target_arch = "aarch64")]
            {
                quantize_neon(x, &mut xq[..n])
            }
            #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
            {
                quantize_scalar(x, &mut xq[..n])
            }
        };
        Self { xq, len: n, scale }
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
        let xq = &qx.as_slice()[..n];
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
            for (o, row) in w.chunks_exact(n).enumerate() {
                y[o] = dot_i8_neon(row, xq) as f32 * k + self.b[o];
            }
            return;
        }
        #[allow(unreachable_code)]
        for (o, row) in w.chunks_exact(n).enumerate() {
            y[o] = dot_i8_scalar(row, xq) as f32 * k + self.b[o];
        }
    }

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
    let y = 1.0 - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t * (-a * a).exp();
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

/// Single query multi head attention over `n` cached keys/values.
fn attend(q: &[f32], k: &[f32], v: &[f32], n: usize, out: &mut [f32], heads: usize, d: usize, sc: &mut [f32]) {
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

/// Per thread temporaries.
pub struct Scratch {
    x: Vec<f32>,
    y: Vec<f32>,
    q: Vec<f32>,
    a: Vec<f32>,
    tmp: Vec<f32>,
    ff: Vec<f32>,
    sc: Vec<f32>,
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

    pub fn scratch(&self) -> Scratch {
        let d = self.d;
        Scratch { x: vec![0.0; d], y: vec![0.0; d], q: vec![0.0; d], a: vec![0.0; d], tmp: vec![0.0; d], ff: vec![0.0; self.ff_dim], sc: vec![0.0; 128] }
    }

    pub fn new_dec(&self) -> Dec {
        let n = self.max_pos * self.d;
        Dec { k: vec![vec![0.0; n]; self.dec.len()], v: vec![vec![0.0; n]; self.dec.len()] }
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
        let mut tmp = vec![0f32; d];
        let mut ff = vec![0f32; self.ff_dim];
        let mut sc = vec![0f32; s.max(1)];
        for l in &self.enc {
            for i in 0..s {
                let r = i * d..(i + 1) * d;
                l.n1.apply(&x[r.clone()], &mut y[r.clone()]);
                let qy = QuantInput::quantize(&y[r.clone()]);
                l.q.mv_quant(&qy, &mut q[r.clone()]);
                l.k.mv_quant(&qy, &mut k[r.clone()]);
                l.v.mv_quant(&qy, &mut v[r.clone()]);
            }
            for i in 0..s {
                let r = i * d..(i + 1) * d;
                attend(&q[r.clone()], &k, &v, s, &mut a[r.clone()], self.heads, d, &mut sc);
                l.o.mv(&a[r.clone()], &mut tmp);
                for j in 0..d {
                    x[i * d + j] += tmp[j];
                }
            }
            for i in 0..s {
                let r = i * d..(i + 1) * d;
                l.n2.apply(&x[r.clone()], &mut y[r.clone()]);
                l.fa.mv(&y[r.clone()], &mut ff);
                gelu_in_place(&self.gelu, &mut ff);
                l.fb.mv(&ff, &mut tmp);
                for j in 0..d {
                    x[i * d + j] += tmp[j];
                }
            }
        }
        let mut mem = vec![0f32; s * d];
        for i in 0..s {
            let r = i * d..(i + 1) * d;
            self.ne.apply(&x[r.clone()], &mut mem[r]);
        }
        let mut ck = vec![vec![0f32; s * d]; self.dec.len()];
        let mut cv = vec![vec![0f32; s * d]; self.dec.len()];
        for i in 0..s {
            let r = i * d..(i + 1) * d;
            let qm = QuantInput::quantize(&mem[r.clone()]);
            for (li, l) in self.dec.iter().enumerate() {
                l.ck.mv_quant(&qm, &mut ck[li][r.clone()]);
                l.cv.mv_quant(&qm, &mut cv[li][r.clone()]);
            }
        }
        Enc { ids: src.to_vec(), ck, cv }
    }

    /// Consumes `token` at position `pos` and writes log-probabilities over the target vocabulary into `out`.
    pub fn step(&self, e: &Enc, st: &mut Dec, token: usize, pos: usize, r: &mut Scratch, out: &mut [f32]) {
        let d = self.d;
        let sqrt_d = (d as f32).sqrt();
        for j in 0..d {
            r.x[j] = self.te[token * d + j] * sqrt_d + self.tp[pos * d + j];
        }
        let s = e.ids.len();
        for (li, l) in self.dec.iter().enumerate() {
            l.n1.apply(&r.x, &mut r.y);
            let qy = QuantInput::quantize(&r.y);
            l.sq.mv_quant(&qy, &mut r.q);
            l.sk.mv_quant(&qy, &mut st.k[li][pos * d..(pos + 1) * d]);
            l.sv.mv_quant(&qy, &mut st.v[li][pos * d..(pos + 1) * d]);
            attend(&r.q, &st.k[li], &st.v[li], pos + 1, &mut r.a, self.heads, d, &mut r.sc);
            l.so.mv(&r.a, &mut r.tmp);
            for j in 0..d {
                r.x[j] += r.tmp[j];
            }
            l.n2.apply(&r.x, &mut r.y);
            l.cq.mv(&r.y, &mut r.q);
            attend(&r.q, &e.ck[li], &e.cv[li], s, &mut r.a, self.heads, d, &mut r.sc);
            l.co.mv(&r.a, &mut r.tmp);
            for j in 0..d {
                r.x[j] += r.tmp[j];
            }
            l.n3.apply(&r.x, &mut r.y);
            l.fa.mv(&r.y, &mut r.ff);
            gelu_in_place(&self.gelu, &mut r.ff);
            l.fb.mv(&r.ff, &mut r.tmp);
            for j in 0..d {
                r.x[j] += r.tmp[j];
            }
        }
        self.nd.apply(&r.x, &mut r.y);
        self.out.mv(&r.y, out);
        let mx = out[..self.n_tgt].iter().cloned().fold(f32::MIN, f32::max);
        let z: f32 = out[..self.n_tgt].iter().map(|v| (v - mx).exp()).sum();
        let lz = mx + z.ln();
        for v in out[..self.n_tgt].iter_mut() {
            *v -= lz;
        }
    }

    /// Teacher forced log P(candidate | source) for every token sequence `[BOS, c1..cn, EOS]`.
    /// Sequences that share a prefix reuse the decoder state, so they are scored in sorted order.
    pub fn score(&self, e: &Enc, seqs: &[Vec<usize>]) -> Vec<f32> {
        let mut r = self.scratch();
        let mut st = self.new_dec();
        let mut order: Vec<usize> = (0..seqs.len()).collect();
        order.sort_by(|&a, &b| seqs[a].cmp(&seqs[b]));
        let mut lp: Vec<Vec<f32>> = vec![vec![0.0; self.n_tgt.max(self.out.n_out)]; self.max_pos];
        let mut consumed: Vec<usize> = Vec::new();
        let mut res = vec![-1e9f32; seqs.len()];
        for &ci in &order {
            let t = &seqs[ci];
            if t.len() < 2 || t.len() > self.max_pos {
                continue;
            }
            let mut common = 0;
            while common < consumed.len() && common < t.len() - 1 && consumed[common] == t[common] {
                common += 1;
            }
            consumed.truncate(common);
            for j in common..t.len() - 1 {
                self.step(e, &mut st, t[j], j, &mut r, &mut lp[j]);
                consumed.push(t[j]);
            }
            let mut s = 0.0;
            for j in 0..t.len() - 1 {
                s += lp[j][t[j + 1]];
            }
            res[ci] = s;
        }
        res
    }

    /// Beam search. Returns `(token ids without BOS/EOS, log-prob)` best first.
    pub fn beam(&self, e: &Enc, k: usize) -> Vec<(Vec<usize>, f32)> {
        if k == 0 {
            return Vec::new();
        }
        let v = self.n_tgt;
        let max_steps = 34.min(self.max_pos - 1);
        let mut r = self.scratch();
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
        let mut lp = vec![0f32; self.n_tgt.max(self.out.n_out)];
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
            for b in 0..k {
                if fin[b] {
                    cand.push((sc[b], b, 0));
                    continue;
                }
                if sc[b] < -5e8 {
                    continue;
                }
                self.step(e, &mut cur[b], ys[b][pos], pos, &mut r, &mut lp);
                for t in 2..v {
                    cand.push((sc[b] + lp[t], b, t));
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
    fn simd_quantize_matches_scalar() {
        let mut rng = Rng(246813579);
        let lengths = [0usize, 1, 7, 15, 16, 31, 32, 48, 256, 768];
        let tie_pattern = [0.5f32, -0.5, 1.5, -1.5, 2.5, -2.5, 126.5, -126.5, 0.0, -0.0, 127.0, -127.0];

        let check_case = |label: &str, x: &[f32]| {
            let mut ref_buf = [MaybeUninit::<i8>::uninit(); MAX_IN];
            let ref_scale = quantize_scalar(x, &mut ref_buf[..x.len()]);
            // SAFETY: `quantize_scalar` initialized all `x.len()` elements of `ref_buf[..x.len()]`.
            let ref_slice: &[i8] = unsafe { std::slice::from_raw_parts(ref_buf.as_ptr() as *const i8, x.len()) };

            let got = QuantInput::quantize(x);
            assert_eq!(got.scale.to_bits(), ref_scale.to_bits(), "{label}: scale mismatch");
            assert_eq!(got.as_slice(), ref_slice, "{label}: quantized bytes mismatch");
        };

        for &n in &lengths {
            let random_x: Vec<f32> = (0..n).map(|_| rng.next_f32(5.0)).collect();
            check_case(&format!("random n={n}"), &random_x);

            let zeros = vec![0.0f32; n];
            let qz = QuantInput::quantize(&zeros);
            assert_eq!(qz.scale.to_bits(), 1.0f32.to_bits(), "zeros n={n}: scale must be 1.0");
            assert!(qz.as_slice().iter().all(|&b| b == 0), "zeros n={n}: all bytes must be 0");
            check_case(&format!("zeros n={n}"), &zeros);

            let neg_zeros = vec![-0.0f32; n];
            check_case(&format!("neg_zeros n={n}"), &neg_zeros);

            let mut ties: Vec<f32> = (0..n).map(|i| tie_pattern[i % tie_pattern.len()]).collect();
            if n > 0 {
                ties[0] = 127.0;
            }
            check_case(&format!("ties n={n}"), &ties);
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
        // (proving KV prefix copies across steps and layers are exact).
        let max_steps = 34.min(max_pos - 1);
        let seqs: Vec<Vec<usize>> = got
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
        for ((toks, beam_lp), &tf_lp) in got.iter().zip(&scored) {
            assert!(
                (beam_lp - tf_lp).abs() < 1e-5,
                "toks={toks:?}: beam_lp={beam_lp} != teacher_forced={tf_lp}"
            );
        }

        // Verify deterministic golden outputs across repeated runs.
        let got2 = model.beam(&enc, k);
        assert_eq!(got.len(), got2.len());
        for ((t1, s1), (t2, s2)) in got.iter().zip(&got2) {
            assert_eq!(t1, t2);
            assert_eq!(s1.to_bits(), s2.to_bits());
        }
    }
}
