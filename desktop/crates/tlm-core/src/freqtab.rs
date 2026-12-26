//! Zero-dependency binary fuse filter reader for `freq_ne.bin` (`v11` spelling frequencies).
//! Mirrors `TlmFreqTab.kt` and `FreqTab` in `docs/tlm.js`: 16-bit slots XOR to
//! `(12-bit fingerprint, 4-bit log-spaced count level)`. Lookups allocate nothing.

const MAGIC: u32 = 0x3146_4c54; // "TLF1" little-endian

pub struct FreqTab {
    seed: u32,
    seg_len: usize,
    segs: u64,
    base: f64,
    step: f64,
    slots: Vec<u16>,
}

impl FreqTab {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() <= 28 {
            return Err("not a frequency table".into());
        }
        let u32_le = |off: usize| u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
        let f32_le = |off: usize| f32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
        if u32_le(0) != MAGIC {
            return Err("not a frequency table".into());
        }
        let seed = u32_le(4);
        let _word_count = u32_le(8);
        let seg_len = u32_le(12) as usize;
        let segs = u32_le(16) as u64;
        let base = f32_le(20) as f64;
        let step = f32_le(24) as f64;
        if seg_len == 0 || !seg_len.is_power_of_two() {
            return Err("damaged frequency table".into());
        }
        let body = &bytes[28..];
        if body.len() % 2 != 0 {
            return Err("damaged frequency table".into());
        }
        let slot_count = body.len() / 2;
        if slot_count as u64 != (segs + 2) * (seg_len as u64) {
            return Err("damaged frequency table".into());
        }
        let mut slots = Vec::with_capacity(slot_count);
        for chunk in body.chunks_exact(2) {
            slots.push(u16::from_le_bytes([chunk[0], chunk[1]]));
        }
        Ok(Self { seed, seg_len, segs, base, step, slots })
    }

    #[inline]
    fn mix(x: u32) -> u32 {
        let mut h = x ^ (x >> 16);
        h = h.wrapping_mul(0x85EB_CA6B);
        h ^= h >> 13;
        h = h.wrapping_mul(0xC2B2_AE35);
        h ^ (h >> 16)
    }

    /// `ln(count)`, or `None` when the spelling was never seen.
    pub fn logf(&self, w: &str) -> Option<f64> {
        let mut a = 0x811C_9DC5u32 ^ self.seed;
        let mut b = 0x9E37_79B9u32 ^ self.seed;
        for c in w.encode_utf16() {
            let cu = c as u32;
            a = (a ^ cu).wrapping_mul(16_777_619);
            b = (b ^ cu).wrapping_mul(0x85EB_CA6B);
            b ^= b >> 13;
        }
        a = Self::mix(a);
        b = Self::mix(b);
        let m = self.seg_len - 1;
        let s = (((a as u64) * self.segs) >> 32) as usize * self.seg_len;
        let h0 = (b as usize) & m;
        let h1 = (((b >> 11) ^ a) as usize) & m;
        let h2 = (Self::mix(a ^ b) as usize) & m;
        let x = self.slots[s + h0] ^ self.slots[s + self.seg_len + h1] ^ self.slots[s + 2 * self.seg_len + h2];
        let level = x & 15;
        if level != 0 && (u32::from(x >> 4) == (Self::mix(a.wrapping_add(b)) >> 20)) {
            Some(self.base + self.step * f64::from(level - 1))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_and_corrupt_buffers() {
        assert!(FreqTab::parse(&[]).is_err());
        assert!(FreqTab::parse(&[0u8; 28]).is_err());
        assert!(FreqTab::parse(&[0u8; 64]).is_err());
        let mut bad_len = vec![0u8; 32];
        bad_len[0..4].copy_from_slice(&MAGIC.to_le_bytes());
        bad_len[12..16].copy_from_slice(&4u32.to_le_bytes()); // seg_len = 4
        bad_len[16..20].copy_from_slice(&1u32.to_le_bytes()); // segs = 1 -> expects 12 slots = 24 bytes
        assert!(FreqTab::parse(&bad_len).is_err());
    }
}
