//! Dependency free inference for the character level encoder/decoder transformer.
//!
//! Weights stay int8 in memory (about 6 MB) and are expanded on the fly inside the dot product, so the whole
//! model costs its file size in RAM. Activations are f32. The decoder keeps a key/value cache, which makes a
//! beam search or a teacher forced score cost one single-token step per character.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

struct Raw {
    dims: Vec<usize>,
    kind: u8,
    scale: f32,
    scales_off: usize,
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
            let (scale, scales_off, size) = match kind {
                0 => (1.0, 0, cnt * 4),
                1 => {
                    if o + 4 > b.len() {
                        return Err("truncated weight file".into());
                    }
                    let s = rd_f32(b, o);
                    o += 4;
                    (s, 0, cnt)
                }
                _ => {
                    let rows = dims[0];
                    let so = o;
                    if o + rows * 4 > b.len() {
                        return Err("truncated weight file".into());
                    }
                    o += rows * 4;
                    (1.0, so, cnt)
                }
            };
            if o + size > b.len() {
                return Err("truncated weight file".into());
            }
            t.insert(name, Raw { dims, kind, scale, scales_off, off: o });
            o += size;
        }
        Ok(Weights { data: Arc::new(bytes), t })
    }

    fn has(&self, name: &str) -> bool {
        self.t.contains_key(name)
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

impl Lin {
    #[inline]
    fn mv(&self, x: &[f32], y: &mut [f32]) {
        let n = self.n_in;
        let bytes = &self.data[self.off..self.off + self.n_out * n];
        // SAFETY: u8 and i8 have identical layout.
        let w: &[i8] = unsafe { std::slice::from_raw_parts(bytes.as_ptr() as *const i8, bytes.len()) };
        let mut xq = [0i8; MAX_IN];
        let mx = x[..n].iter().fold(0f32, |m, v| m.max(v.abs()));
        let sx = if mx > 0.0 { mx / 127.0 } else { 1.0 };
        let inv = 1.0 / sx;
        for (q, v) in xq.iter_mut().zip(&x[..n]) {
            *q = (v * inv).round().clamp(-127.0, 127.0) as i8;
        }
        let k = sx * self.scale;
        for (o, row) in w.chunks_exact(n).enumerate() {
            y[o] = dot_i8(row, &xq[..n]) as f32 * k + self.b[o];
        }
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

/// Single query multi head attention over `n` cached keys/values, with optional masked key positions.
fn attend(q: &[f32], k: &[f32], v: &[f32], n: usize, out: &mut [f32], heads: usize, d: usize, sc: &mut [f32], skip: Option<&[bool]>) {
    let dk = d / heads;
    let scale = 1.0 / (dk as f32).sqrt();
    for h in 0..heads {
        let ho = h * dk;
        let qh = &q[ho..ho + dk];
        let mut mx = f32::MIN;
        for j in 0..n {
            if skip.map_or(false, |sk| sk[j]) {
                sc[j] = f32::MIN;
                continue;
            }
            let s = dot(qh, &k[j * d + ho..j * d + ho + dk]) * scale;
            sc[j] = s;
            if s > mx {
                mx = s;
            }
        }
        let mut z = 0.0;
        for j in 0..n {
            if skip.map_or(false, |sk| sk[j]) {
                sc[j] = 0.0;
                continue;
            }
            let e = (sc[j] - mx).exp();
            sc[j] = e;
            z += e;
        }
        let inv = if z > 0.0 { 1.0 / z } else { 0.0 };
        let o = &mut out[ho..ho + dk];
        o.fill(0.0);
        for j in 0..n {
            let p = sc[j] * inv;
            if p == 0.0 {
                continue;
            }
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
                l.q.mv(&y[r.clone()], &mut q[r.clone()]);
                l.k.mv(&y[r.clone()], &mut k[r.clone()]);
                l.v.mv(&y[r.clone()], &mut v[r.clone()]);
            }
            for i in 0..s {
                let r = i * d..(i + 1) * d;
                attend(&q[r.clone()], &k, &v, s, &mut a[r.clone()], self.heads, d, &mut sc, None);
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
        for (li, l) in self.dec.iter().enumerate() {
            for i in 0..s {
                let r = i * d..(i + 1) * d;
                l.ck.mv(&mem[r.clone()], &mut ck[li][r.clone()]);
                l.cv.mv(&mem[r.clone()], &mut cv[li][r]);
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
            l.sq.mv(&r.y, &mut r.q);
            l.sk.mv(&r.y, &mut st.k[li][pos * d..(pos + 1) * d]);
            l.sv.mv(&r.y, &mut st.v[li][pos * d..(pos + 1) * d]);
            attend(&r.q, &st.k[li], &st.v[li], pos + 1, &mut r.a, self.heads, d, &mut r.sc, None);
            l.so.mv(&r.a, &mut r.tmp);
            for j in 0..d {
                r.x[j] += r.tmp[j];
            }
            l.n2.apply(&r.x, &mut r.y);
            l.cq.mv(&r.y, &mut r.q);
            attend(&r.q, &e.ck[li], &e.cv[li], s, &mut r.a, self.heads, d, &mut r.sc, None);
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
        let v = self.n_tgt;
        let mut r = self.scratch();
        let mut states: Vec<Dec> = (0..k).map(|_| self.new_dec()).collect();
        let mut ys: Vec<Vec<usize>> = (0..k).map(|_| vec![1]).collect();
        let mut sc: Vec<f32> = (0..k).map(|i| if i == 0 { 0.0 } else { -1e9 }).collect();
        let mut fin = vec![false; k];
        let mut lp = vec![0f32; self.n_tgt.max(self.out.n_out)];
        let max_steps = 34.min(self.max_pos - 1);
        for _ in 0..max_steps {
            let l = ys[0].len();
            let mut cand: Vec<(f32, usize, usize)> = Vec::with_capacity(k * v);
            for b in 0..k {
                if fin[b] {
                    cand.push((sc[b], b, 0));
                    continue;
                }
                if sc[b] < -5e8 {
                    continue;
                }
                self.step(e, &mut states[b], ys[b][l - 1], l - 1, &mut r, &mut lp);
                for t in 2..v {
                    cand.push((sc[b] + lp[t], b, t));
                }
            }
            if cand.is_empty() {
                break;
            }
            cand.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal).then((a.1 * v + a.2).cmp(&(b.1 * v + b.2))));
            let n = k.min(cand.len());
            let mut nys = Vec::with_capacity(k);
            let mut nst: Vec<Dec> = Vec::with_capacity(k);
            let mut nfin = Vec::with_capacity(k);
            let mut nsc = Vec::with_capacity(k);
            for &(s, b, t) in cand.iter().take(n) {
                let mut y = ys[b].clone();
                y.push(t);
                nys.push(y);
                nst.push(states[b].clone());
                nfin.push(fin[b] || t == 2);
                nsc.push(s);
            }
            while nys.len() < k {
                let mut y = ys[0].clone();
                y.push(0);
                nys.push(y);
                nst.push(states[0].clone());
                nfin.push(true);
                nsc.push(-1e9);
            }
            ys = nys;
            states = nst;
            fin = nfin;
            sc = nsc;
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

struct CtxBlk {
    ln1: LNorm,
    qkv: Lin,
    o: Lin,
    ln2: LNorm,
    f1: Lin,
    f2: Lin,
}

/// Stage 2: 3-layer, d=96, 4-head bidirectional context scorer over an 11-token window (centre = `<mask>`).
pub struct CtxNet {
    data: Arc<Vec<u8>>,
    emb_off: usize,
    emb_scales_off: usize,
    vocab_size: usize,
    d: usize,
    heads: usize,
    w: usize,
    centre: usize,
    ff_dim: usize,
    pos: Vec<f32>,
    cbias: Vec<f32>,
    blocks: Vec<CtxBlk>,
    ln: LNorm,
    proj: Lin,
    gelu: Vec<f32>,
    vocab: HashMap<String, usize>,
    h_cache: Mutex<HashMap<Vec<usize>, Vec<f32>>>,
}

impl CtxNet {
    pub fn new(w: &Weights, vocab_text: &str) -> Result<CtxNet, String> {
        let emb = w.t.get("emb").ok_or_else(|| "ctx.tlmw missing emb".to_string())?;
        if emb.kind != 2 || emb.dims.len() != 2 {
            return Err("ctx.tlmw emb must be 2D per-row int8".into());
        }
        let vocab_size = emb.dims[0];
        let d = emb.dims[1];
        let pos = w.floats("pos");
        if d == 0 || pos.len() % d != 0 {
            return Err("ctx.tlmw invalid pos shape".into());
        }
        let win_len = pos.len() / d;
        let centre = win_len / 2;
        let cbias = w.floats("cbias");
        if cbias.len() != vocab_size {
            return Err("ctx.tlmw cbias size mismatch".into());
        }
        let n_l = (0..16).take_while(|l| w.has(&format!("blocks.{l}.qkv.weight"))).count();
        if n_l == 0 {
            return Err("ctx.tlmw has no transformer blocks".into());
        }
        let blocks: Vec<CtxBlk> = (0..n_l)
            .map(|l| {
                let p = format!("blocks.{l}");
                CtxBlk {
                    ln1: w.norm(&format!("{p}.ln1")),
                    qkv: w.lin(&format!("{p}.qkv")),
                    o: w.lin(&format!("{p}.o")),
                    ln2: w.norm(&format!("{p}.ln2")),
                    f1: w.lin(&format!("{p}.f1")),
                    f2: w.lin(&format!("{p}.f2")),
                }
            })
            .collect();
        let ff_dim = blocks[0].f1.n_out;
        let heads = 4;
        let mut vocab = HashMap::with_capacity(vocab_size);
        for (i, line) in vocab_text.lines().enumerate() {
            if !line.is_empty() || i < vocab_size {
                vocab.insert(line.to_string(), i);
            }
        }
        Ok(CtxNet {
            data: w.data.clone(),
            emb_off: emb.off,
            emb_scales_off: emb.scales_off,
            vocab_size,
            d,
            heads,
            w: win_len,
            centre,
            ff_dim,
            pos,
            cbias,
            blocks,
            ln: w.norm("ln"),
            proj: w.lin("proj"),
            gelu: gelu_table(),
            vocab,
            h_cache: Mutex::new(HashMap::new()),
        })
    }

    pub fn vocab_id(&self, tok: &str) -> Option<usize> {
        self.vocab.get(tok).copied()
    }

    #[inline]
    fn emb_row(&self, id: usize, out: &mut [f32]) {
        let idx = if id < self.vocab_size { id } else { 1 };
        let scale = rd_f32(&self.data, self.emb_scales_off + idx * 4);
        let base = self.emb_off + idx * self.d;
        for j in 0..self.d {
            out[j] = self.data[base + j] as i8 as f32 * scale;
        }
    }

    fn encode_window(&self, win: &[usize]) -> Vec<f32> {
        let d = self.d;
        let n = self.w;
        let mut skip = vec![false; n];
        let mut x = vec![0f32; n * d];
        for i in 0..n {
            let id = win.get(i).copied().unwrap_or(0);
            if id == 0 {
                skip[i] = true;
                continue;
            }
            self.emb_row(id, &mut x[i * d..(i + 1) * d]);
            for j in 0..d {
                x[i * d + j] += self.pos[i * d + j];
            }
        }
        let mut y = vec![0f32; n * d];
        let mut qkv = vec![0f32; n * 3 * d];
        let mut k = vec![0f32; n * d];
        let mut v = vec![0f32; n * d];
        let mut a = vec![0f32; d];
        let mut tmp = vec![0f32; d];
        let mut ff = vec![0f32; self.ff_dim];
        let mut sc = vec![0f32; n.max(1)];
        let n_l = self.blocks.len();
        for (bi, b) in self.blocks.iter().enumerate() {
            let last = bi + 1 == n_l;
            for i in 0..n {
                if skip[i] {
                    continue;
                }
                let r = i * d..(i + 1) * d;
                b.ln1.apply(&x[r.clone()], &mut y[r.clone()]);
                b.qkv.mv(&y[r.clone()], &mut qkv[i * 3 * d..(i + 1) * 3 * d]);
                k[r.clone()].copy_from_slice(&qkv[i * 3 * d + d..i * 3 * d + 2 * d]);
                v[r].copy_from_slice(&qkv[i * 3 * d + 2 * d..i * 3 * d + 3 * d]);
            }
            for i in 0..n {
                if (last && i != self.centre) || skip[i] {
                    continue;
                }
                let r = i * d..(i + 1) * d;
                attend(&qkv[i * 3 * d..i * 3 * d + d], &k, &v, n, &mut a, self.heads, d, &mut sc, Some(&skip));
                b.o.mv(&a, &mut tmp);
                for j in 0..d {
                    x[i * d + j] += tmp[j];
                }
                b.ln2.apply(&x[r.clone()], &mut y[r.clone()]);
                b.f1.mv(&y[r], &mut ff);
                gelu_in_place(&self.gelu, &mut ff);
                b.f2.mv(&ff, &mut tmp);
                for j in 0..d {
                    x[i * d + j] += tmp[j];
                }
            }
        }
        let mut hn = vec![0f32; d];
        let mut h = vec![0f32; d];
        self.ln.apply(&x[self.centre * d..(self.centre + 1) * d], &mut hn);
        self.proj.mv(&hn, &mut h);
        h
    }

    /// Returns contextual logits for each candidate vocabulary id given an 11-token context window.
    pub fn score(&self, win: &[usize], cand: &[usize]) -> Vec<f32> {
        let key = win.to_vec();
        let cached = self.h_cache.lock().unwrap().get(&key).cloned();
        let h = match cached {
            Some(h) => h,
            None => {
                let computed = self.encode_window(win);
                let mut cache = self.h_cache.lock().unwrap();
                if cache.len() >= 512 {
                    cache.clear();
                }
                cache.insert(key, computed.clone());
                computed
            }
        };
        let mut e = vec![0f32; self.d];
        cand.iter()
            .map(|&id| {
                let idx = if id < self.vocab_size { id } else { 1 };
                self.emb_row(idx, &mut e);
                dot(&h, &e) + self.cbias[idx]
            })
            .collect()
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

    #[cfg(feature = "bundled")]
    #[test]
    fn ctx_net_matches_ort_logits() {
        let w = Weights::parse(include_bytes!("../../../data/ctx.tlmw").to_vec()).expect("valid ctx.tlmw");
        let ctx = CtxNet::new(&w, include_str!("../../../data/ctx_vocab.txt")).expect("valid CtxNet");
        // Golden logits from docs/model/ctx.int8.onnx via onnxruntime (including right-padded and both-side-padded windows).
        let cases: [([usize; 11], [usize; 5], [f32; 5]); 5] = [
            (
                [2552, 1911, 1534, 811, 925, 2, 228, 52, 528, 2440, 1949],
                [2738, 1512, 1821, 2912, 2189],
                [-5.1186, -6.2159, -3.9617, -6.0123, -1.7943],
            ),
            (
                [1897, 1632, 1681, 2805, 834, 2, 0, 0, 0, 0, 0],
                [103, 2295, 2189, 2540, 529],
                [6.5841, 1.0122, -1.4009, -4.1857, -0.1091],
            ),
            (
                [0, 0, 0, 1625, 243, 2, 1444, 1269, 0, 0, 0],
                [375, 27, 2012, 1578, 1942],
                [-1.6674, 4.9818, -4.0663, 1.2519, -2.8196],
            ),
            (
                [774, 1847, 2292, 1152, 1384, 2, 2415, 2942, 1140, 2057, 2850],
                [1952, 2521, 2066, 2112, 1168],
                [-5.0414, -3.8853, -1.2464, -0.7482, 3.7662],
            ),
            (
                [2625, 407, 1737, 2165, 2536, 2, 1128, 932, 1270, 1459, 2157],
                [2668, 221, 2802, 1595, 1075],
                [-4.6648, -1.1593, -4.0527, -2.8762, -1.1326],
            ),
        ];
        for (ci, (win, cand, expected)) in cases.iter().enumerate() {
            let got = ctx.score(win, cand);
            assert_eq!(got.len(), expected.len());
            let mut max_diff = 0.0f32;
            for (g, e) in got.iter().zip(expected.iter()) {
                max_diff = max_diff.max((g - e).abs());
            }
            assert!(max_diff < 0.25, "case {ci}: max |dlogit| = {max_diff}, got={got:?}, expected={expected:?}");
            let argmax_got = got.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap().0;
            let argmax_exp = expected.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap().0;
            assert_eq!(argmax_got, argmax_exp, "case {ci}: argmax mismatch");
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
}
