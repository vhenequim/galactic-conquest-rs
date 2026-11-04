//! A sound file's index, read with seeks: chunk headers, `Info` chunks
//! and config chunks are read; sample and stream data stay on disk until
//! a sample is decoded.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Mutex;

use super::config::{self, Entry};
use super::info::{self, Header, SampleInfo};
use super::{FORMAT_ADPCM, Pcm, SoundError, adpcm, keys};

/// Random access to a file's bytes.
pub trait ReadAt: Send + Sync {
    /// Fills `buf` from `offset`.
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()>;
    fn size(&self) -> u64;
}

impl ReadAt for Vec<u8> {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
        let start = usize::try_from(offset).unwrap_or(usize::MAX);
        let src = start.checked_add(buf.len()).and_then(|end| self.get(start..end));
        let src = src.ok_or_else(|| std::io::Error::from(std::io::ErrorKind::UnexpectedEof))?;
        buf.copy_from_slice(src);
        Ok(())
    }

    fn size(&self) -> u64 {
        self.len() as u64
    }
}

/// A file on disk, read with seeks.
pub struct FileSource {
    file: Mutex<std::fs::File>,
    len: u64,
}

impl FileSource {
    pub fn open(path: &Path) -> std::io::Result<FileSource> {
        let file = std::fs::File::open(path)?;
        let len = file.metadata()?.len();
        Ok(FileSource { file: Mutex::new(file), len })
    }
}

impl ReadAt for FileSource {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
        let mut f = self.file.lock().unwrap_or_else(|e| e.into_inner());
        f.seek(SeekFrom::Start(offset))?;
        f.read_exact(buf)
    }

    fn size(&self) -> u64 {
        self.len
    }
}

/// Bytes of a file: where they start and how many.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub offset: u64,
    pub len: u64,
}

/// A sample bank.
#[derive(Debug, Clone)]
pub struct Bank {
    /// Hash of the bank's name (`global`, `tat2gcw`).
    pub name: u32,
    pub format: u32,
    /// The `lvl_` sub-level the bank sits in, if any.
    pub sublevel: Option<u32>,
    pub samples: Vec<SampleInfo>,
    /// `None` for a bank whose samples live in another file.
    pub data: Option<Span>,
    /// Byte offset in `data` of every stored sample, by id.
    offsets: HashMap<u32, (u64, usize)>,
}

impl Bank {
    fn new(header: Header, samples: Vec<SampleInfo>, data: Option<Span>, sublevel: Option<u32>) -> Bank {
        let mut offsets = HashMap::new();
        let mut off = 0u64;
        for (i, s) in samples.iter().enumerate() {
            if s.alias.is_none() {
                offsets.entry(s.id).or_insert((off, i));
                off += u64::from(s.size) + u64::from(s.padding);
            }
        }
        Bank {
            name: header.get(keys::NAME).unwrap_or(0),
            format: header.get(keys::FORMAT).unwrap_or(super::FORMAT_PCM16),
            sublevel,
            samples,
            data,
            offsets,
        }
    }

    /// Whether the bank stores sample `id` (directly or as an alias of a
    /// stored one).
    pub fn has(&self, id: u32) -> bool {
        self.data.is_some() && self.locate(id).is_some()
    }

    /// Offset in `data` and info of the stored bytes of `id`.
    fn locate(&self, id: u32) -> Option<(u64, &SampleInfo)> {
        let mut id = id;
        for _ in 0..4 {
            if let Some(&(off, i)) = self.offsets.get(&id) {
                return Some((off, &self.samples[i]));
            }
            id = self.samples.iter().find(|s| s.id == id)?.alias?;
        }
        None
    }
}

/// A stream: music, voice or ambience segments.
#[derive(Debug, Clone)]
pub struct Stream {
    pub name: u32,
    pub format: u32,
    /// Channels of one sub-stream.
    pub channels: u16,
    pub channel_interleave: u32,
    pub substreams: u32,
    pub substream_interleave: u32,
    pub segments: Vec<SampleInfo>,
    pub data: Span,
}

impl Stream {
    fn new(header: Header, segments: Vec<SampleInfo>, data: Span) -> Stream {
        Stream {
            name: header.get(keys::NAME).unwrap_or(0),
            format: header.get(keys::FORMAT).unwrap_or(FORMAT_ADPCM),
            channels: header.get(keys::NUM_CHANNELS).unwrap_or(1).clamp(1, 8) as u16,
            channel_interleave: header.get(keys::CHANNEL_INTERLEAVE).unwrap_or(4).max(1),
            substreams: header.get(keys::NUM_SUB_STREAMS).unwrap_or(1).clamp(1, 8),
            substream_interleave: header.get(keys::SUB_STREAM_INTERLEAVE).unwrap_or(0),
            segments,
            data,
        }
    }

    /// Where segment `i` starts in each sub-stream, and its bytes per
    /// sub-stream: segments are stored one after another.
    pub fn segment_range(&self, i: usize) -> Option<(u64, u64)> {
        let n = u64::from(self.substreams);
        let mut off = 0u64;
        for s in self.segments.get(..i)? {
            off += (u64::from(s.size) + u64::from(s.padding)) / n;
        }
        Some((off, u64::from(self.segments.get(i)?.size) / n))
    }
}

/// A config chunk (`snd_`, `mus_`, `ffx_`).
#[derive(Debug, Clone)]
pub struct Config {
    pub kind: [u8; 4],
    pub sublevel: Option<u32>,
    pub name: Option<u32>,
    pub entries: Vec<Entry>,
}

/// The index of one sound file.
pub struct SoundFile {
    src: Box<dyn ReadAt>,
    pub banks: Vec<Bank>,
    pub streams: Vec<Stream>,
    pub configs: Vec<Config>,
}

/// Largest `Info` or config chunk read; anything larger is not a real one.
const MAX_READ: u64 = 64 << 20;
/// How deep chunks nest at most.
const MAX_DEPTH: usize = 16;

impl SoundFile {
    /// Indexes a file on disk. With `sublevel`, `lvl_` sections of other
    /// sub-levels are skipped (the top level is always read).
    pub fn open(path: &Path, sublevel: Option<u32>) -> Result<SoundFile, SoundError> {
        SoundFile::read(Box::new(FileSource::open(path)?), sublevel)
    }

    /// Indexes the bytes of `src`.
    pub fn read(src: Box<dyn ReadAt>, sublevel: Option<u32>) -> Result<SoundFile, SoundError> {
        let mut f = SoundFile { src, banks: Vec::new(), streams: Vec::new(), configs: Vec::new() };
        let mut head = [0u8; 8];
        f.src.read_at(0, &mut head)?;
        if &head[0..4] != b"ucfb" {
            return Err(SoundError::NotUcfb);
        }
        let size = u64::from(u32::from_le_bytes([head[4], head[5], head[6], head[7]]));
        let end = (8 + size).min(f.src.size());
        f.walk(8, end, None, sublevel, 0)?;
        Ok(f)
    }

    fn header(&self, pos: u64) -> Result<(u32, [u8; 4], u64), SoundError> {
        let mut h = [0u8; 8];
        self.src.read_at(pos, &mut h)?;
        let id = [h[0], h[1], h[2], h[3]];
        Ok((u32::from_le_bytes(id), id, u64::from(u32::from_le_bytes([h[4], h[5], h[6], h[7]]))))
    }

    fn bytes(&self, span: Span, id: u32) -> Result<Vec<u8>, SoundError> {
        if span.len > MAX_READ {
            return Err(SoundError::TooLarge { id, offset: span.offset, size: span.len });
        }
        let mut buf = vec![0u8; span.len as usize];
        self.src.read_at(span.offset, &mut buf)?;
        Ok(buf)
    }

    /// The direct children of `[start, end)`: `(id, raw id, payload span)`.
    fn children(&self, start: u64, end: u64) -> Result<Vec<(u32, [u8; 4], Span)>, SoundError> {
        let mut out = Vec::new();
        let mut pos = start;
        while pos + 8 <= end {
            let (id, raw, size) = self.header(pos)?;
            let data = pos + 8;
            if data + size > end {
                return Err(SoundError::Truncated { id, offset: pos, size });
            }
            out.push((id, raw, Span { offset: data, len: size }));
            pos = (data + size + 3) & !3;
        }
        Ok(out)
    }

    fn walk(
        &mut self,
        start: u64,
        end: u64,
        level: Option<u32>,
        want: Option<u32>,
        depth: usize,
    ) -> Result<(), SoundError> {
        if depth > MAX_DEPTH {
            return Ok(());
        }
        for (id, raw, span) in self.children(start, end)? {
            match id {
                keys::SOUND_BANK_LIST | keys::STREAM_LIST => {
                    self.walk(span.offset, span.offset + span.len, level, want, depth + 1)?
                }
                keys::SAMPLE_BANK | keys::STREAM => {
                    let kids = self.children(span.offset, span.offset + span.len)?;
                    let Some(&(_, _, info_span)) = kids.iter().find(|k| k.0 == keys::INFO) else { continue };
                    let data = kids.iter().find(|k| k.0 == keys::DATA).map(|k| k.2);
                    let (header, entries) = info::parse(&self.bytes(info_span, id)?);
                    if id == keys::SAMPLE_BANK {
                        self.banks.push(Bank::new(header, entries, data, level));
                    } else if let Some(data) = data {
                        self.streams.push(Stream::new(header, entries, data));
                    }
                }
                _ if &raw == b"lvl_" => {
                    if span.len < 8 {
                        continue;
                    }
                    let mut h = [0u8; 4];
                    self.src.read_at(span.offset, &mut h)?;
                    let sub = u32::from_le_bytes(h);
                    if want.is_none_or(|w| w == sub) {
                        self.walk(span.offset + 8, span.offset + span.len, Some(sub), want, depth + 1)?;
                    }
                }
                _ if raw[3] == b'_' && raw[..3].iter().all(u8::is_ascii_lowercase) => {
                    let (name, entries) = config::read(&self.bytes(span, id)?);
                    self.configs.push(Config { kind: raw, sublevel: level, name, entries });
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// The bank holding sample `id` with its data, if any.
    pub fn bank_with(&self, id: u32) -> Option<&Bank> {
        self.banks.iter().find(|b| b.has(id))
    }

    /// Decodes bank sample `id` (following aliases).
    pub fn bank_sample(&self, id: u32) -> Option<Result<Pcm, SoundError>> {
        let bank = self.bank_with(id)?;
        let (off, s) = bank.locate(id)?;
        let data = bank.data?;
        let span = Span { offset: data.offset + off, len: u64::from(s.size).min(data.len.saturating_sub(off)) };
        let rate = s.frequency;
        let format = bank.format;
        Some(self.bytes(span, id).map(|b| {
            let samples = if format == FORMAT_ADPCM {
                adpcm::decode(&b, 1, 4)
            } else {
                b.as_chunks::<2>().0.iter().map(|x| i16::from_le_bytes(*x)).collect()
            };
            Pcm::mono(rate, samples)
        }))
    }

    /// The stream named `name` (hash), if this file has it.
    pub fn stream(&self, name: u32) -> Option<&Stream> {
        self.streams.iter().find(|s| s.name == name)
    }

    /// Decodes segment `id` of `stream`: every sub-stream's channels, the
    /// first sub-stream's first.
    pub fn stream_segment(&self, stream: &Stream, id: u32) -> Option<Result<Pcm, SoundError>> {
        let i = stream.segments.iter().position(|s| s.id == id)?;
        let (off, len) = stream.segment_range(i)?;
        let rate = stream.segments[i].frequency;
        let block = u64::from(stream.substream_interleave);
        let n = u64::from(stream.substreams);
        let mut out: Option<Pcm> = None;
        for k in 0..n {
            let bytes = if n == 1 || block == 0 {
                let span = Span { offset: stream.data.offset + off, len: len.min(stream.data.len.saturating_sub(off)) };
                self.bytes(span, id)
            } else {
                self.substream_bytes(stream, k, off, len)
            };
            let bytes = match bytes {
                Ok(b) => b,
                Err(e) => return Some(Err(e)),
            };
            let pcm = Pcm {
                rate,
                channels: stream.channels,
                samples: adpcm::decode(&bytes, usize::from(stream.channels), stream.channel_interleave as usize),
            };
            out = Some(match out {
                None => pcm,
                Some(prev) => prev.with_channels_of(&pcm),
            });
        }
        out.map(Ok)
    }

    /// Bytes `[off, off + len)` of sub-stream `k`, which owns every `n`th
    /// block of `SubStreamInterleave` bytes from block `k`.
    fn substream_bytes(&self, stream: &Stream, k: u64, off: u64, len: u64) -> Result<Vec<u8>, SoundError> {
        let block = u64::from(stream.substream_interleave);
        let n = u64::from(stream.substreams);
        if len > MAX_READ {
            return Err(SoundError::TooLarge { id: stream.name, offset: stream.data.offset, size: len });
        }
        let mut out = Vec::with_capacity(len as usize);
        let mut pos = off;
        while pos < off + len {
            let b = pos / block;
            let inner = pos % block;
            let take = (block - inner).min(off + len - pos);
            let file_off = (b * n + k) * block + inner;
            if file_off + take > stream.data.len {
                break;
            }
            let mut buf = vec![0u8; take as usize];
            self.src.read_at(stream.data.offset + file_off, &mut buf)?;
            out.extend_from_slice(&buf);
            pos += take;
        }
        Ok(out)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::sound::config::tests::{chunk, data};

    fn words(w: &[u32]) -> Vec<u8> {
        w.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    fn hchunk(id: u32, payload: &[u8]) -> Vec<u8> {
        chunk(&id.to_le_bytes(), payload)
    }

    /// A bank: one 4-sample PCM sample `0xaa` at 22050 Hz, an alias
    /// `0xbb` of it, then sample `0xcc` (2 samples).
    pub fn bank_file() -> Vec<u8> {
        let info = words(&[
            keys::NAME,
            crate::sound::hash("global"),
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
            keys::PADDING,
            0,
            keys::SAMPLE_END,
            keys::SAMPLE,
            keys::ID,
            0xbb,
            keys::ALIAS,
            0xaa,
            keys::SAMPLE_END,
            keys::SAMPLE,
            keys::ID,
            0xcc,
            keys::FREQUENCY,
            11025,
            keys::SIZE,
            4,
            keys::PADDING,
            0,
            keys::SAMPLE_END,
        ]);
        let pcm: Vec<u8> = [1i16, 2, 3, 4, -5, -6].iter().flat_map(|s| s.to_le_bytes()).collect();
        let bank = hchunk(keys::SAMPLE_BANK, &[hchunk(keys::INFO, &info), hchunk(keys::DATA, &pcm)].concat());
        chunk(b"ucfb", &hchunk(keys::SOUND_BANK_LIST, &bank))
    }

    /// A stream with two mono segments, then a sub-level with a config.
    pub fn stream_file() -> Vec<u8> {
        let seg = |pred: i16| {
            let mut b = vec![0u8; adpcm::BLOCK];
            b[0..2].copy_from_slice(&pred.to_le_bytes());
            b
        };
        let info = words(&[
            keys::NAME,
            crate::sound::hash("vo"),
            keys::FORMAT,
            5,
            keys::NUM_CHANNELS,
            1,
            keys::SEGMENT_INFO,
            keys::SAMPLE,
            keys::ID,
            1,
            keys::FREQUENCY,
            22050,
            keys::SIZE,
            36,
            keys::PADDING,
            0,
            keys::SAMPLE_END,
            keys::SAMPLE,
            keys::ID,
            2,
            keys::FREQUENCY,
            22050,
            keys::SIZE,
            72,
            keys::SAMPLE_END,
        ]);
        let stream_data = [seg(111), seg(222), seg(333)].concat();
        let stream = hchunk(keys::STREAM, &[hchunk(keys::INFO, &info), hchunk(keys::DATA, &stream_data)].concat());
        let snd = chunk(b"snd_", &[chunk(b"NAME", &5u32.to_le_bytes()), data(keys::SOUND_PROPERTIES, &[])].concat());
        let mut lvl = crate::sound::hash("sub").to_le_bytes().to_vec();
        lvl.extend_from_slice(&(snd.len() as u32).to_le_bytes());
        lvl.extend_from_slice(&snd);
        chunk(b"ucfb", &[hchunk(keys::STREAM_LIST, &stream), chunk(b"lvl_", &lvl)].concat())
    }

    #[test]
    fn banks_decode_by_id_and_follow_aliases() {
        let f = SoundFile::read(Box::new(bank_file()), None).unwrap();
        assert_eq!(f.banks.len(), 1);
        assert_eq!(f.banks[0].name, crate::sound::hash("global"));
        let a = f.bank_sample(0xaa).unwrap().unwrap();
        assert_eq!((a.rate, a.channels, a.samples.as_slice()), (22050, 1, [1, 2, 3, 4].as_slice()));
        assert_eq!(f.bank_sample(0xbb).unwrap().unwrap().samples, [1, 2, 3, 4]);
        let c = f.bank_sample(0xcc).unwrap().unwrap();
        assert_eq!((c.rate, c.samples.as_slice()), (11025, [-5, -6].as_slice()));
        assert!(f.bank_sample(0xdd).is_none());
    }

    #[test]
    fn streams_segments_and_sublevels() {
        let f = SoundFile::read(Box::new(stream_file()), None).unwrap();
        assert_eq!(f.streams.len(), 1);
        let s = f.stream(crate::sound::hash("vo")).unwrap();
        let one = f.stream_segment(s, 1).unwrap().unwrap();
        assert_eq!(one.samples.len(), adpcm::SAMPLES_PER_BLOCK);
        assert_eq!(one.samples[0], 111);
        let two = f.stream_segment(s, 2).unwrap().unwrap();
        assert_eq!(two.samples.len(), 2 * adpcm::SAMPLES_PER_BLOCK);
        assert_eq!((two.samples[0], two.samples[65]), (222, 333));
        assert_eq!(f.configs.len(), 1);
        assert_eq!(f.configs[0].sublevel, Some(crate::sound::hash("sub")));
        assert_eq!(&f.configs[0].kind, b"snd_");
        assert_eq!(f.configs[0].name, Some(5));
        // Another sub-level wanted: the config is skipped.
        let g = SoundFile::read(Box::new(stream_file()), Some(crate::sound::hash("other"))).unwrap();
        assert!(g.configs.is_empty() && g.streams.len() == 1);
        // Not a ucfb file.
        assert!(matches!(SoundFile::read(Box::new(vec![0u8; 16]), None), Err(SoundError::NotUcfb)));
    }

    #[test]
    fn substreams_interleave_in_blocks() {
        // Two sub-streams of mono ADPCM in 36-byte blocks: block 0 is
        // sub-stream 0, block 1 sub-stream 1, block 2 sub-stream 0 ...
        let blk = |pred: i16| {
            let mut b = vec![0u8; 36];
            b[0..2].copy_from_slice(&pred.to_le_bytes());
            b
        };
        let data = [blk(10), blk(-10), blk(20), blk(-20)].concat();
        let s = Stream {
            name: 1,
            format: 5,
            channels: 1,
            channel_interleave: 4,
            substreams: 2,
            substream_interleave: 36,
            segments: vec![SampleInfo { id: 9, frequency: 44100, size: 144, ..Default::default() }],
            data: Span { offset: 0, len: data.len() as u64 },
        };
        let f = SoundFile { src: Box::new(data), banks: Vec::new(), streams: Vec::new(), configs: Vec::new() };
        let p = f.stream_segment(&s, 9).unwrap().unwrap();
        assert_eq!(p.channels, 2);
        assert_eq!(p.frames(), 2 * adpcm::SAMPLES_PER_BLOCK);
        assert_eq!((p.samples[0], p.samples[1]), (10, -10));
        let f65 = 2 * adpcm::SAMPLES_PER_BLOCK;
        assert_eq!((p.samples[f65], p.samples[f65 + 1]), (20, -20));
    }
}
