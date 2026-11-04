//! Decoded audio: interleaved 16-bit frames, and the few transforms a
//! game needs on them (a WAV file, a low-passed copy, a downmix).

/// Interleaved signed 16-bit samples.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pcm {
    pub rate: u32,
    pub channels: u16,
    pub samples: Vec<i16>,
}

impl Pcm {
    pub fn mono(rate: u32, samples: Vec<i16>) -> Pcm {
        Pcm { rate, channels: 1, samples }
    }

    /// Frames (samples per channel).
    pub fn frames(&self) -> usize {
        self.samples.len() / usize::from(self.channels.max(1))
    }

    /// Length in seconds.
    pub fn seconds(&self) -> f32 {
        if self.rate == 0 { 0.0 } else { self.frames() as f32 / self.rate as f32 }
    }

    /// Highest sample rate a clip may claim; a WAV player refuses rate 0.
    pub const MAX_RATE: u32 = 192_000;

    /// Whether it can be played: a sane rate, at most 8 channels, and at
    /// least one frame. A mod's bank (untrusted) can say anything.
    pub fn is_playable(&self) -> bool {
        (1..=Pcm::MAX_RATE).contains(&self.rate) && (1..=8).contains(&self.channels) && self.frames() > 0
    }

    /// Largest absolute sample, 0..1.
    pub fn peak(&self) -> f32 {
        self.samples.iter().map(|s| i32::from(*s).unsigned_abs()).max().unwrap_or(0) as f32 / 32768.0
    }

    /// A 16-bit PCM WAV file of the samples. The rate is clamped to
    /// 1..=[`Pcm::MAX_RATE`] (a WAV of rate 0 makes the player panic), and
    /// the data to what a WAV header can count.
    pub fn to_wav(&self) -> Vec<u8> {
        let ch = self.channels.max(1);
        let rate = self.rate.clamp(1, Pcm::MAX_RATE);
        let max_samples = (u32::MAX as usize - 36) / 2;
        let samples = &self.samples[..self.samples.len().min(max_samples)];
        let data_len = (samples.len() * 2) as u32;
        let mut out = Vec::with_capacity(44 + data_len as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_len).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&ch.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&rate.saturating_mul(2 * u32::from(ch)).to_le_bytes());
        out.extend_from_slice(&ch.saturating_mul(2).to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        for s in samples {
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    }

    /// A copy through a two-pole low-pass at `cutoff` Hz, scaled by
    /// `gain`: the sound heard through a wall or from far away.
    pub fn low_passed(&self, cutoff: f32, gain: f32) -> Pcm {
        let ch = usize::from(self.channels.max(1));
        let a = if self.rate == 0 {
            1.0
        } else {
            1.0 - (-std::f32::consts::TAU * cutoff.max(10.0) / self.rate as f32).exp()
        };
        let mut s1 = vec![0.0f32; ch];
        let mut s2 = vec![0.0f32; ch];
        let samples = self
            .samples
            .iter()
            .enumerate()
            .map(|(i, x)| {
                let c = i % ch;
                s1[c] += a * (f32::from(*x) - s1[c]);
                s2[c] += a * (s1[c] - s2[c]);
                (s2[c] * gain).clamp(-32768.0, 32767.0) as i16
            })
            .collect();
        Pcm { rate: self.rate, channels: self.channels, samples }
    }

    /// The first two channels, with channels 3 and 4 (a rear pair) mixed
    /// in at `rear`; a mono or stereo sound is returned as it is.
    pub fn fold_to_stereo(&self, rear: f32) -> Pcm {
        let ch = usize::from(self.channels);
        if ch <= 2 {
            return self.clone();
        }
        let samples = self
            .samples
            .chunks_exact(ch)
            .flat_map(|f| {
                let l = f32::from(f[0]) + rear * f32::from(f[2]);
                let r = f32::from(f[1]) + rear * f.get(3).map_or(0.0, |x| f32::from(*x));
                let k = 1.0 / (1.0 + rear);
                [(l * k) as i16, (r * k) as i16]
            })
            .collect();
        Pcm { rate: self.rate, channels: 2, samples }
    }

    /// Two sounds of the same rate and channels as one, channel by
    /// channel: `other`'s channels after this one's.
    pub fn with_channels_of(&self, other: &Pcm) -> Pcm {
        let (a, b) = (usize::from(self.channels.max(1)), usize::from(other.channels.max(1)));
        let frames = self.frames().min(other.frames());
        let mut samples = Vec::with_capacity(frames * (a + b));
        for f in 0..frames {
            samples.extend_from_slice(&self.samples[f * a..f * a + a]);
            samples.extend_from_slice(&other.samples[f * b..f * b + b]);
        }
        Pcm { rate: self.rate, channels: (a + b) as u16, samples }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header_and_transforms() {
        let p = Pcm { rate: 22050, channels: 2, samples: vec![0, 1, -1, i16::MAX] };
        let w = p.to_wav();
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(&w[8..16], b"WAVEfmt ");
        assert_eq!(u16::from_le_bytes([w[22], w[23]]), 2);
        assert_eq!(u32::from_le_bytes(w[24..28].try_into().unwrap()), 22050);
        assert_eq!(w.len(), 44 + 8);
        assert_eq!(p.frames(), 2);
        // A low pass keeps a constant and damps an alternation.
        let dc = Pcm::mono(44100, vec![10_000; 2000]);
        assert!((dc.low_passed(1000.0, 1.0).samples[1999] - 10_000).abs() < 10);
        let hf = Pcm::mono(44100, (0..2000).map(|i| if i % 2 == 0 { 10_000 } else { -10_000 }).collect());
        assert!(hf.low_passed(1000.0, 1.0).samples[1000..].iter().all(|s| s.abs() < 1500));
        // Four channels fold to two, two concatenate to four.
        let quad = Pcm { rate: 1, channels: 4, samples: vec![100, 200, 100, 200] };
        assert_eq!(quad.fold_to_stereo(1.0).samples, [100, 200]);
        let front = Pcm { rate: 1, channels: 2, samples: vec![1, 2, 3, 4] };
        assert_eq!(front.with_channels_of(&front).samples, [1, 2, 1, 2, 3, 4, 3, 4]);
    }

    #[test]
    fn a_clip_without_a_rate_is_not_playable_and_never_writes_rate_0() {
        // A bank entry without a Frequency tag decodes at rate 0.
        let bad = Pcm::mono(0, vec![1, 2, 3]);
        assert!(!bad.is_playable());
        let w = bad.to_wav();
        assert_eq!(u32::from_le_bytes(w[24..28].try_into().unwrap()), 1);
        assert!(!Pcm::mono(u32::MAX, vec![1]).is_playable());
        assert!(!Pcm::mono(22050, Vec::new()).is_playable());
        assert!(Pcm::mono(22050, vec![1]).is_playable());
        // An absurd rate does not overflow the byte rate.
        let w = Pcm { rate: u32::MAX, channels: 8, samples: vec![0; 8] }.to_wav();
        assert_eq!(u32::from_le_bytes(w[24..28].try_into().unwrap()), Pcm::MAX_RATE);
    }
}
