//! The keyframe curve codec of `TADA`.
//!
//! A curve is one channel (a quaternion component or a translation axis)
//! with one value per frame, as a byte stream of raw `i16` steps:
//!
//! ```text
//! i16           first frame's value
//! then, until every frame has a value:
//!   0x80, u8 n  hold: repeat the current value for n more frames
//!   0x81, i16 v jump: the next frame's value is v
//!   other i8 d  delta: the next frame's value is current + d
//! ```
//!
//! The caller scales the steps: quaternion components are `v / 2047`,
//! translations `bias + v * scale` with the per-bone `TNJA` parameters.

/// Why a curve did not decode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CurveError {
    #[error("curve offset {0:#x} is past the end of TADA")]
    BadOffset(usize),
    #[error("curve at {offset:#x} ends after {decoded} of {frames} frames")]
    Truncated { offset: usize, decoded: usize, frames: usize },
}

/// Decode `frames` raw steps starting at `offset` in `data`. Returns the
/// values and the offset just past the curve. A hold that runs past the
/// last frame is cut (the retail data never does that, but it is harmless).
pub fn decode(data: &[u8], offset: usize, frames: usize) -> Result<(Vec<i16>, usize), CurveError> {
    let mut out = Vec::with_capacity(frames);
    if frames == 0 {
        return Ok((out, offset));
    }
    let truncated = |decoded| CurveError::Truncated { offset, decoded, frames };
    let i16_at = |p: usize| data.get(p..p + 2).map(|b| i16::from_le_bytes([b[0], b[1]]));
    let mut p = offset;
    let mut v = i16_at(p).ok_or(if offset >= data.len() { CurveError::BadOffset(offset) } else { truncated(0) })?;
    p += 2;
    out.push(v);
    while out.len() < frames {
        let &code = data.get(p).ok_or(truncated(out.len()))?;
        p += 1;
        match code {
            0x80 => {
                let &n = data.get(p).ok_or(truncated(out.len()))?;
                p += 1;
                let n = usize::from(n).min(frames - out.len());
                out.extend(std::iter::repeat_n(v, n));
            }
            0x81 => {
                v = i16_at(p).ok_or(truncated(out.len()))?;
                p += 2;
                out.push(v);
            }
            d => {
                v = v.wrapping_add(i16::from(d as i8));
                out.push(v);
            }
        }
    }
    Ok((out, p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_all_three_codes() {
        // 2047, hold 3, +1, -2, jump to -5.
        let data = [0xff, 0x07, 0x80, 0x03, 0x01, 0xfe, 0x81, 0xfb, 0xff, 0xaa];
        let (v, end) = decode(&data, 0, 7).unwrap();
        assert_eq!(v, [2047, 2047, 2047, 2047, 2048, 2046, -5]);
        assert_eq!(end, 9);
    }

    #[test]
    fn reports_truncation_and_bad_offsets() {
        assert_eq!(decode(&[0, 0], 4, 1), Err(CurveError::BadOffset(4)));
        assert!(matches!(decode(&[0, 0, 0x81, 1], 0, 3), Err(CurveError::Truncated { decoded: 1, .. })));
        assert_eq!(decode(&[1, 0, 0x80, 200], 0, 3).unwrap(), (vec![1, 1, 1], 4));
    }
}
