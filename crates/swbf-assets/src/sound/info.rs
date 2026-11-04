//! The `Info` chunk of a sample bank or stream: a flat run of u32 tags,
//! most followed by one u32 value. `SampleInfo` / `SegmentInfo` open the
//! entry list, `Sample` opens an entry and `SampleEnd` closes it; the
//! chunk ends in zero padding.

use super::keys;

/// One sample of a bank, or one segment of a stream.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SampleInfo {
    /// Hash of the sample's source file name.
    pub id: u32,
    pub frequency: u32,
    /// Bytes stored (all sub-streams together for a stream segment).
    pub size: u32,
    pub size_samples: u32,
    pub padding: u32,
    /// Another sample whose bytes this one reuses; it stores none itself.
    pub alias: Option<u32>,
}

/// The header fields (before the entries), in order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Header {
    pub fields: Vec<(u32, u32)>,
}

impl Header {
    pub fn get(&self, key: u32) -> Option<u32> {
        self.fields.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
    }
}

/// Parses an `Info` payload.
pub fn parse(data: &[u8]) -> (Header, Vec<SampleInfo>) {
    let words: Vec<u32> = data.as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w)).collect();
    let mut header = Header::default();
    let mut entries = Vec::new();
    let mut cur: Option<SampleInfo> = None;
    let mut i = 0;
    while i < words.len() {
        let k = words[i];
        if k == 0 && cur.is_none() && words.get(i + 1).is_none_or(|v| *v == 0) {
            break; // zero fill at the end of the chunk
        }
        match k {
            keys::SAMPLE_INFO | keys::SEGMENT_INFO => {
                i += 1;
                continue;
            }
            keys::SAMPLE => {
                entries.extend(cur.take());
                cur = Some(SampleInfo::default());
                i += 1;
                continue;
            }
            keys::SAMPLE_END => {
                entries.extend(cur.take());
                i += 1;
                continue;
            }
            _ => {}
        }
        let v = words.get(i + 1).copied().unwrap_or(0);
        i += 2;
        match &mut cur {
            Some(s) => match k {
                keys::ID => s.id = v,
                keys::FREQUENCY => s.frequency = v,
                keys::SIZE => s.size = v,
                keys::SIZE_SAMPLES => s.size_samples = v,
                keys::PADDING => s.padding = v,
                keys::ALIAS => s.alias = Some(v),
                _ => {}
            },
            None => header.fields.push((k, v)),
        }
    }
    entries.extend(cur.take());
    (header, entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An `Info` payload from tag/value words.
    pub fn words(w: &[u32]) -> Vec<u8> {
        w.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    #[test]
    fn header_then_entries_then_padding() {
        let data = words(&[
            keys::NAME,
            7,
            keys::FORMAT,
            2,
            keys::SAMPLE_INFO,
            keys::SAMPLE,
            keys::ID,
            0xaa,
            keys::FREQUENCY,
            22050,
            keys::SIZE,
            8,
            keys::SIZE_SAMPLES,
            4,
            keys::PADDING,
            0,
            keys::SAMPLE_END,
            keys::SAMPLE,
            keys::ID,
            0xbb,
            keys::ALIAS,
            0xaa,
            keys::SAMPLE_END,
            0,
            0,
            0,
        ]);
        let (h, e) = parse(&data);
        assert_eq!(h.get(keys::NAME), Some(7));
        assert_eq!(h.get(keys::FORMAT), Some(2));
        assert_eq!(e.len(), 2);
        assert_eq!((e[0].id, e[0].frequency, e[0].size, e[0].alias), (0xaa, 22050, 8, None));
        assert_eq!((e[1].id, e[1].alias), (0xbb, Some(0xaa)));
    }
}
