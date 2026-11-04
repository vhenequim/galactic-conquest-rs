//! Sounds: the sample banks, streams and sound configs of the PC sound
//! files (`sound/common.bnk`, `sound/<world>.lvl`, `sound/global.lvl`,
//! `core.lvl`).
//!
//! Every id below the `ucfb` root and every name is a 32-bit FNV-1a hash
//! ([`hash`], the same as [`ucfb::fnv1a`]): each byte is OR'd with 0x20
//! before hashing, which lowercases letters (and turns `_` into 0x7f).
//!
//! ```text
//! ucfb
//!   SoundBankList -> SampleBank -> Info, Data   sound effects, PCM16 mono
//!   StreamList    -> Stream     -> Info, Data   music, voice, ambience; IMA ADPCM
//!   snd_ / mus_ / ffx_                          sound configs (literal ids)
//!   lvl_ {u32 sub-level hash, u32 size}          the same chunks per sub-level
//! ```
//!
//! `Info` is a flat list of u32 tag/value pairs ([`info`]): the header,
//! then `SampleInfo`/`SegmentInfo`, then one entry per sample opened by
//! `Sample` and closed by `SampleEnd` (`ID`, `Frequency`, `Size`,
//! `SizeSamples`, `Padding`, optionally `Alias`). Bank samples sit back
//! to back in `Data` in entry order, `Size + Padding` bytes each; an
//! aliased entry stores nothing. A bank whose `Info` has no `Data` (the
//! world banks, flag `0x694aaa0b` = 1) points at samples held in
//! `common.bnk`.
//!
//! Streams are IMA ADPCM ([`adpcm`]); a stream with two sub-streams (the
//! four-channel ambience) interleaves them in `SubStreamInterleave`-byte
//! blocks.
//!
//! A sound is found by its *property* name, the name ODF and mission
//! scripts use (`imp_weap_inf_rifle_fire`): the sub-level's `snd_` config
//! ([`config`]) gives its parameters, the template it inherits from
//! (`core.lvl`) and its samples or stream segments ([`library`]).
//!
//! Files are read with seeks, never whole: `global.lvl` is 739 MB and
//! only the few segments a game uses are read ([`file`]).

pub mod adpcm;
pub mod config;
pub mod file;
pub mod info;
pub mod library;
pub mod pcm;

pub use file::{FileSource, ReadAt, SoundFile};
pub use library::{Foley, Property, SoundLibrary, SoundParams};
pub use pcm::Pcm;

/// The engine's name hash ([`ucfb::fnv1a`]), usable in constants.
pub const fn hash(name: &str) -> u32 {
    let b = name.as_bytes();
    let mut h: u32 = 0x811c_9dc5;
    let mut i = 0;
    while i < b.len() {
        h ^= (b[i] | 0x20) as u32;
        h = h.wrapping_mul(0x0100_0193);
        i += 1;
    }
    h
}

/// Chunk ids and keys, as hashes.
pub mod keys {
    use super::hash;

    pub const SOUND_BANK_LIST: u32 = hash("SoundBankList");
    pub const SAMPLE_BANK: u32 = hash("SampleBank");
    pub const STREAM_LIST: u32 = hash("StreamList");
    pub const STREAM: u32 = hash("Stream");
    pub const INFO: u32 = hash("Info");
    pub const DATA: u32 = hash("Data");

    pub const NAME: u32 = hash("Name");
    pub const FORMAT: u32 = hash("Format");
    pub const NUM_CHANNELS: u32 = hash("NumChannels");
    pub const CHANNEL_INTERLEAVE: u32 = hash("ChannelInterleave");
    pub const NUM_SUB_STREAMS: u32 = hash("NumSubStreams");
    pub const SUB_STREAM_INTERLEAVE: u32 = hash("SubStreamInterleave");
    pub const SAMPLE_INFO: u32 = hash("SampleInfo");
    pub const SEGMENT_INFO: u32 = hash("SegmentInfo");
    pub const SAMPLE: u32 = hash("Sample");
    pub const SAMPLE_END: u32 = hash("SampleEnd");
    pub const ID: u32 = hash("ID");
    pub const FREQUENCY: u32 = hash("Frequency");
    pub const SIZE: u32 = hash("Size");
    pub const SIZE_SAMPLES: u32 = hash("SizeSamples");
    pub const PADDING: u32 = hash("Padding");
    pub const ALIAS: u32 = hash("Alias");

    // Config entries and fields.
    pub const SOUND_PROPERTIES: u32 = hash("SoundProperties");
    pub const SOUND_STREAM_PROPERTIES: u32 = hash("SoundStreamProperties");
    pub const SOUNDSTREAM: u32 = hash("soundstream");
    pub const INHERIT: u32 = hash("Inherit");
    pub const STREAM_FIELD: u32 = hash("Stream");
    pub const SEGMENT: u32 = hash("Segment");
    pub const GAIN: u32 = hash("Gain");
    pub const GAIN_DEV: u32 = hash("GainDev");
    pub const PITCH: u32 = hash("Pitch");
    pub const PITCH_DEV: u32 = hash("PitchDev");
    pub const MIN_DISTANCE: u32 = hash("MinDistance");
    pub const MAX_DISTANCE: u32 = hash("MaxDistance");
    pub const MUTE_DISTANCE: u32 = hash("MuteDistance");
    pub const ROLL_OFF: u32 = hash("RollOff");
    pub const LOOPING: u32 = hash("Looping");
    pub const MODE_3D: u32 = hash("Mode3D");
    pub const PLAY_PROBABILITY: u32 = hash("PlayProbability");
    pub const FOLEY_FX_SOLDIER: u32 = hash("FoleyFXSoldier");
    pub const FOLEY_FX_GROUP: u32 = hash("FoleyFXGroup");
    pub const FOLEY_FX: u32 = hash("FoleyFX");
    pub const CLASS: u32 = hash("Class");
}

/// Format 2: 16-bit PCM. Format 5: IMA ADPCM.
pub const FORMAT_PCM16: u32 = 2;
pub const FORMAT_ADPCM: u32 = 5;

/// Why a sound file could not be read.
#[derive(Debug, thiserror::Error)]
pub enum SoundError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("not a ucfb file")]
    NotUcfb,
    #[error("chunk {id:08x} at {offset:#x} runs past its parent ({size} bytes)")]
    Truncated { id: u32, offset: u64, size: u64 },
    #[error("chunk {id:08x} at {offset:#x} is too large to read ({size} bytes)")]
    TooLarge { id: u32, offset: u64, size: u64 },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_match_the_engine_and_the_known_ids() {
        for name in ["SoundBankList", "imp_weap_inf_rifle_fire", "tat2gcw", "Stream"] {
            assert_eq!(hash(name), ucfb::fnv1a(name), "{name}");
        }
        assert_eq!(keys::SOUND_BANK_LIST, 0x5e26_2256);
        assert_eq!(keys::SAMPLE_BANK, 0x9a64_4d15);
        assert_eq!(keys::STREAM_LIST, 0x5bb9_7f21);
        assert_eq!(keys::STREAM, 0x5f6f_6d65);
        assert_eq!(keys::INFO, 0x0fb4_0705);
        assert_eq!(keys::DATA, 0xd872_e2a5);
        assert_eq!(keys::SAMPLE, 0x96e3_82a7);
        assert_eq!(keys::SAMPLE_END, 0x2e78_9fb4);
        assert_eq!(keys::ALIAS, 0x7d26_8157);
    }
}
