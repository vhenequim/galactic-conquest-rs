//! IMA ADPCM as the PC streams store it (`Format` 5): blocks of 36 bytes
//! per channel. Each channel's block starts with a 4-byte header (i16
//! predictor, u8 step index, u8 reserved); then the channels alternate in
//! runs of `ChannelInterleave` (4) bytes, two samples per byte, low nibble
//! first. A block yields 65 samples per channel: the header's predictor
//! is itself a sample (the step from one block's last sample to the next
//! block's predictor is an ordinary step), then 64 nibbles.

/// Bytes per channel in one block.
pub const BLOCK: usize = 36;
/// Samples per channel one block decodes to.
pub const SAMPLES_PER_BLOCK: usize = 65;

const INDEX: [i32; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];
const STEP: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107,
    118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963,
    1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894,
    6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794,
    32767,
];

#[derive(Clone, Copy)]
struct Channel {
    predictor: i32,
    index: i32,
}

impl Channel {
    fn nibble(&mut self, n: u8) -> i16 {
        let step = STEP[self.index as usize];
        let mut diff = step >> 3;
        if n & 1 != 0 {
            diff += step >> 2;
        }
        if n & 2 != 0 {
            diff += step >> 1;
        }
        if n & 4 != 0 {
            diff += step;
        }
        if n & 8 != 0 {
            self.predictor -= diff;
        } else {
            self.predictor += diff;
        }
        self.predictor = self.predictor.clamp(-32768, 32767);
        self.index = (self.index + INDEX[usize::from(n)]).clamp(0, 88);
        self.predictor as i16
    }
}

/// Decodes `data` (whole blocks; a trailing partial block is ignored)
/// into interleaved 16-bit frames of `channels` channels.
pub fn decode(data: &[u8], channels: usize, interleave: usize) -> Vec<i16> {
    let channels = channels.max(1);
    let interleave = interleave.max(1);
    let block = BLOCK * channels;
    let mut out = Vec::with_capacity(data.len() / block * SAMPLES_PER_BLOCK * channels);
    let mut per: Vec<Vec<i16>> = vec![Vec::with_capacity(SAMPLES_PER_BLOCK); channels];
    for b in data.chunks_exact(block) {
        let mut state: Vec<Channel> = (0..channels)
            .map(|c| Channel {
                predictor: i32::from(i16::from_le_bytes([b[4 * c], b[4 * c + 1]])),
                index: i32::from(b[4 * c + 2]).min(88),
            })
            .collect();
        for (c, p) in per.iter_mut().enumerate() {
            p.clear();
            p.push(state[c].predictor as i16);
        }
        for (i, run) in b[4 * channels..].chunks(interleave).enumerate() {
            let c = i % channels;
            for &byte in run {
                per[c].push(state[c].nibble(byte & 0x0f));
                per[c].push(state[c].nibble(byte >> 4));
            }
        }
        for f in 0..SAMPLES_PER_BLOCK {
            for p in &per {
                out.push(p.get(f).copied().unwrap_or(0));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_decodes_to_65_samples_starting_at_its_predictor() {
        // Mono: predictor 1000, step index 0, then nibbles of +1 step each.
        let mut b = vec![0u8; BLOCK];
        b[0..2].copy_from_slice(&1000i16.to_le_bytes());
        for x in &mut b[4..] {
            *x = 0x11; // two nibbles of 1: +step/8 + step/4
        }
        let s = decode(&b, 1, 4);
        assert_eq!(s.len(), SAMPLES_PER_BLOCK);
        assert_eq!(s[0], 1000);
        assert!(s.windows(2).all(|w| w[1] >= w[0]), "rising");
        // Two blocks of stereo: interleaved frames, the channels apart.
        let mut st = vec![0u8; 2 * BLOCK];
        st[0..2].copy_from_slice(&100i16.to_le_bytes());
        st[4..6].copy_from_slice(&(-100i16).to_le_bytes());
        let s = decode(&[st.clone(), st].concat(), 2, 4);
        assert_eq!(s.len(), 2 * 2 * SAMPLES_PER_BLOCK);
        assert_eq!((s[0], s[1]), (100, -100));
        // Zero nibbles still move by step/8 (0): the value holds.
        assert_eq!((s[2], s[3]), (100, -100));
        // A partial block decodes to nothing.
        assert!(decode(&[0u8; 10], 1, 4).is_empty());
    }
}
