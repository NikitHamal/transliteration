//! Core pure-Rust `f32` neural network primitives for Byakaran v0.1.

/// RMSNorm: `out[i] = x[i] * rsqrt(mean(x^2) + 1e-6) * weight[i]`.
pub fn rmsnorm(x: &[f32], weight: &[f32], out: &mut [f32]) {
    debug_assert_eq!(x.len(), weight.len());
    debug_assert_eq!(x.len(), out.len());
    let mut ss = 0.0f32;
    for &v in x {
        ss += v * v;
    }
    let inv_rms = 1.0f32 / (ss / (x.len() as f32) + 1e-6f32).sqrt();
    for i in 0..x.len() {
        out[i] = x[i] * inv_rms * weight[i];
    }
}

/// Apply interleaved even/odd RoPE (`base = 10000.0`) in-place to a single head vector of length `head_dim`.
///
/// For `k in 0..head_dim/2`:
/// - `inv[k] = 1.0 / (10000.0 ** (2*k / head_dim))`
/// - `theta = pos * inv[k]`
/// - `out_2k     = x_2k * cos(theta) - x_{2k+1} * sin(theta)`
/// - `out_{2k+1} = x_2k * sin(theta) + x_{2k+1} * cos(theta)`
pub fn apply_rope_interleaved(vec: &mut [f32], pos: usize, inv_freq: &[f32]) {
    debug_assert_eq!(vec.len(), inv_freq.len() * 2);
    let p = pos as f32;
    for (k, &inv) in inv_freq.iter().enumerate() {
        let theta = p * inv;
        let (sin_t, cos_t) = theta.sin_cos();
        let x0 = vec[2 * k];
        let x1 = vec[2 * k + 1];
        vec[2 * k] = x0 * cos_t - x1 * sin_t;
        vec[2 * k + 1] = x0 * sin_t + x1 * cos_t;
    }
}

/// Precompute RoPE inverse frequencies `1.0 / (10000.0 ** (2*k / head_dim))` for `k in 0..head_dim/2`.
pub fn rope_inv_freq(head_dim: usize) -> Vec<f32> {
    let half = head_dim / 2;
    (0..half)
        .map(|k| 1.0f32 / 10000.0f32.powf((2 * k) as f32 / (head_dim as f32)))
        .collect()
}

/// Numerically stable in-place softmax over a slice of logits.
pub fn softmax_inplace(logits: &mut [f32]) {
    if logits.is_empty() {
        return;
    }
    let max_val = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    if !max_val.is_finite() {
        let uniform = 1.0 / (logits.len() as f32);
        for v in logits.iter_mut() {
            *v = uniform;
        }
        return;
    }
    let mut sum = 0.0f32;
    for v in logits.iter_mut() {
        let e = (*v - max_val).exp();
        *v = e;
        sum += e;
    }
    if sum > 0.0 {
        let inv = 1.0 / sum;
        for v in logits.iter_mut() {
            *v *= inv;
        }
    }
}

/// Numerically stable log-softmax: `out[i] = logits[i] - log(sum_j exp(logits[j]))`.
pub fn log_softmax(logits: &[f32], out: &mut [f32]) {
    debug_assert_eq!(logits.len(), out.len());
    if logits.is_empty() {
        return;
    }
    let max_val = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    if !max_val.is_finite() {
        let uniform = -(logits.len() as f32).ln();
        out.fill(uniform);
        return;
    }
    let mut sum_exp = 0.0f32;
    for &v in logits {
        sum_exp += (v - max_val).exp();
    }
    let lse = max_val + sum_exp.ln();
    for (o, &v) in out.iter_mut().zip(logits.iter()) {
        *o = v - lse;
    }
}

#[inline]
pub fn sigmoid(x: f32) -> f32 {
    if x >= 0.0 {
        1.0 / (1.0 + (-x).exp())
    } else {
        let ex = x.exp();
        ex / (1.0 + ex)
    }
}

#[inline]
pub fn silu(x: f32) -> f32 {
    x * sigmoid(x)
}

#[inline]
pub fn dot_f32(a: &[f32], b: &[f32]) -> f32 {
    debug_assert_eq!(a.len(), b.len());
    let mut sum = 0.0f32;
    for i in 0..a.len() {
        sum += a[i] * b[i];
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rmsnorm_matches_formula() {
        let x = [1.0f32, -2.0, 3.0, -4.0];
        let w = [0.5f32, 1.0, 1.5, 2.0];
        let mut out = [0.0f32; 4];
        rmsnorm(&x, &w, &mut out);
        // mean(x^2) = (1+4+9+16)/4 = 7.5
        let inv = 1.0f32 / (7.5f32 + 1e-6).sqrt();
        for i in 0..4 {
            assert!((out[i] - x[i] * inv * w[i]).abs() < 1e-6);
        }
    }

    #[test]
    fn rope_interleaved_preserves_norm_and_rotates_pairs() {
        let inv = rope_inv_freq(64);
        assert_eq!(inv.len(), 32);
        assert!((inv[0] - 1.0).abs() < 1e-6);
        let mut v: Vec<f32> = (0..64).map(|i| (i as f32) * 0.1 - 3.0).collect();
        let norm_before: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        let orig0 = v[0];
        let orig1 = v[1];
        apply_rope_interleaved(&mut v, 5, &inv);
        let norm_after: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((norm_before - norm_after).abs() < 1e-4);
        // First pair (k=0) has inv=1.0, theta=5.0
        let (s, c) = 5.0f32.sin_cos();
        assert!((v[0] - (orig0 * c - orig1 * s)).abs() < 1e-5);
        assert!((v[1] - (orig0 * s + orig1 * c)).abs() < 1e-5);
    }

    #[test]
    fn silu_and_softmax() {
        assert!((silu(0.0) - 0.0).abs() < 1e-6);
        assert!((silu(2.0) - 2.0 / (1.0 + (-2.0f32).exp())).abs() < 1e-6);
        let mut logits = [1.0f32, 2.0, 3.0];
        softmax_inplace(&mut logits);
        let sum: f32 = logits.iter().sum();
        assert!((sum - 1.0).abs() < 1e-6);
        assert!(logits[2] > logits[1] && logits[1] > logits[0]);

        let raw = [1.0f32, 2.0, 3.0];
        let mut lp = [0.0f32; 3];
        log_softmax(&raw, &mut lp);
        for i in 0..3 {
            assert!((lp[i].exp() - logits[i]).abs() < 1e-6);
        }
    }
}
