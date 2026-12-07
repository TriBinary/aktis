//! Render dumps (M15 task 6, ADR 0032): the path tracer's raw accumulation saved to a file,
//! so a render can be continued later or the dumps of several machines summed into one
//! image.
//!
//! A dump holds the sums the shader keeps (an [`Accumulation`]: `layers` `vec4<f32>` per
//! pixel and the two denoiser-feature `vec4`s), the sample index ranges they cover, the
//! project hash and frame they belong to and the project text. Sums of disjoint sample
//! ranges add up to the sums of their union, so merging is adding ([`Dump::merge`]).
//!
//! File layout (little-endian):
//!
//! | Bytes | Field |
//! |---|---|
//! | 8 | magic `AKTISDMP` |
//! | 4 | version ([`VERSION`]) |
//! | 4 + 4 + 4 | width, height, layers |
//! | 4 | samples per pixel |
//! | 4 | animation frame |
//! | 4 × 9 | version 2: 1 for a tile (M15 task 9, else 0); the tile's render rectangle's left column and top row (its size is the width and height above); the whole image's width and height; the tile's core rectangle (x, y, width, height) |
//! | 8 | project hash ([`fnv1a`] of what changes the samples) |
//! | 4 + 8 × n | sample ranges: count, then `start`, `end` (end exclusive) each |
//! | 4 + n | project file text (UTF-8): length, bytes |
//! | 8 + n | payload: length, then zstd (level [`ZSTD_LEVEL`]) of the accumulation's `f32`s and then the features' |

use std::io::Read;
use std::ops::Range;
use std::path::{Path, PathBuf};

use aktis_render::tonemap::Look;
use thiserror::Error;

use crate::Features;
use crate::denoise::{DenoiseInput, Stamp};
use crate::passes::{Passes, Show};
use crate::tiles::{Placement, Rect, Tile};

/// The first eight bytes of a dump.
pub const MAGIC: &[u8; 8] = b"AKTISDMP";
/// Format version this build writes (version 2 adds the tile; version 1 is still read).
pub const VERSION: u32 = 2;
/// zstd compression level.
pub const ZSTD_LEVEL: i32 = 3;
/// File extension, without the dot.
pub const EXTENSION: &str = "dump";
/// `vec4`s of denoiser features per pixel.
const FEATURE_VEC4S: usize = 2;

/// A dump that can't be read, written or merged.
#[derive(Debug, Error)]
pub enum DumpError {
    /// Reading or writing the file failed.
    #[error("{path}: {source}")]
    Io {
        /// The file.
        path: PathBuf,
        /// What went wrong.
        source: std::io::Error,
    },
    /// The file isn't a dump (wrong magic).
    #[error("not a render dump")]
    NotADump,
    /// A dump from another format version.
    #[error("render dump version {0} (this build reads {VERSION})")]
    Version(u32),
    /// The file is cut off or its numbers don't add up.
    #[error("broken render dump: {0}")]
    Corrupt(String),
    /// Dumps that can't be summed: another project, frame, size, tile or layer count.
    #[error("the dumps are of different renders ({0})")]
    Mismatch(&'static str),
    /// Dumps whose sample ranges overlap (the same samples twice).
    #[error("the dumps share samples ({0:?} and {1:?}); render them with different seed offsets")]
    Overlap(Range<u32>, Range<u32>),
}

/// The raw sums of an accumulation, as the shader keeps them (see `trace.wgsl` and
/// [`crate::passes`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Accumulation {
    /// Where the accumulation sits in its image when it is a tile (M15 task 9); `None`:
    /// it is the whole image.
    pub tile: Option<Placement>,
    /// Size in pixels (a tile's: its render rectangle's).
    pub size: (u32, u32),
    /// `vec4`s per pixel in `accum`.
    pub layers: u32,
    /// Samples per pixel (passes) accumulated.
    pub samples: u32,
    /// `layers` `vec4`s per pixel, rows top to bottom.
    pub accum: Vec<[f32; 4]>,
    /// Two `vec4`s per pixel: albedo sum and count, normal sum and coverage sum.
    pub features: Vec<[f32; 4]>,
}

impl Accumulation {
    /// Pixels in the image.
    pub fn pixels(&self) -> usize {
        self.size.0 as usize * self.size.1 as usize
    }

    /// Whether the buffers have one entry per pixel and layer.
    pub fn is_consistent(&self) -> bool {
        self.tile.is_none_or(|t| {
            t.tile.render.size() == self.size
                && Rect::full(t.image).contains(&t.tile.render)
                && t.tile.render.contains(&t.tile.core)
        }) && self.layers >= 1
            && self.accum.len() == self.pixels() * self.layers as usize
            && self.features.len() == self.pixels() * FEATURE_VEC4S
    }

    /// Adds `other`'s sums (another sample range of the same render).
    pub fn add(&mut self, other: &Accumulation) -> Result<(), DumpError> {
        if self.size != other.size {
            return Err(DumpError::Mismatch("size"));
        }
        if self.tile != other.tile {
            return Err(DumpError::Mismatch("tile"));
        }
        if self.layers != other.layers {
            return Err(DumpError::Mismatch("layers"));
        }
        for (a, b) in self
            .accum
            .iter_mut()
            .chain(self.features.iter_mut())
            .zip(other.accum.iter().chain(&other.features))
        {
            for i in 0..4 {
                a[i] += b[i];
            }
        }
        self.samples += other.samples;
        Ok(())
    }

    /// The denoiser's input (and the saved images' source): the mean colour, with pass
    /// layers mixed by `look`'s light groups; the features; the passes.
    pub fn denoise_input(&self, look: &Look, stamp: Stamp) -> DenoiseInput {
        self.denoise_input_shown(look, Show::Image, stamp)
    }

    /// [`Self::denoise_input`] with the colour `show` picks (M21 task 10): with pass layers,
    /// one pass alone instead of the image.
    pub fn denoise_input_shown(&self, look: &Look, show: Show, stamp: Stamp) -> DenoiseInput {
        let passes = (self.layers >= crate::passes::PASS_LAYERS)
            .then(|| Passes::from_sums_layers(self.size, &self.accum, self.layers));
        let color = match &passes {
            Some(p) if look.mixes() || show != Show::Image => p.shown(show, look.groups),
            _ => self
                .accum
                .iter()
                .step_by(self.layers as usize)
                .map(|s| {
                    let n = s[3].max(1.0);
                    [s[0] / n, s[1] / n, s[2] / n]
                })
                .collect(),
        };
        DenoiseInput {
            color,
            features: Features::from_sums(self.size, &self.features),
            passes,
            stamp,
        }
    }
}

/// A render dump: an accumulation and what it belongs to.
#[derive(Debug, Clone, PartialEq)]
pub struct Dump {
    /// Hash of the project settings that change the samples (the app's `dump_hash`).
    pub hash: u64,
    /// Animation frame (0 for stills).
    pub frame: u32,
    /// The sample indices summed, sorted, disjoint; their lengths add up to
    /// `accumulation.samples`.
    pub ranges: Vec<Range<u32>>,
    /// The project file text the render was made from.
    pub project: String,
    /// The sums.
    pub accumulation: Accumulation,
}

fn le_u32(bytes: &[u8], at: &mut usize) -> Result<u32, DumpError> {
    let b = bytes
        .get(*at..*at + 4)
        .ok_or_else(|| DumpError::Corrupt("cut off".into()))?;
    *at += 4;
    Ok(u32::from_le_bytes(b.try_into().expect("4 bytes")))
}

fn le_u64(bytes: &[u8], at: &mut usize) -> Result<u64, DumpError> {
    let b = bytes
        .get(*at..*at + 8)
        .ok_or_else(|| DumpError::Corrupt("cut off".into()))?;
    *at += 8;
    Ok(u64::from_le_bytes(b.try_into().expect("8 bytes")))
}

impl Dump {
    /// Samples per pixel in the dump.
    pub fn samples(&self) -> u32 {
        self.accumulation.samples
    }

    /// The sample index the next pass would use when this dump is continued: the end of its
    /// one range (`None` for a merged dump of several ranges, which can't be continued).
    pub fn next_sample(&self) -> Option<u32> {
        match self.ranges.as_slice() {
            [only] => Some(only.end),
            _ => None,
        }
    }

    /// The file's bytes.
    pub fn encode(&self) -> Result<Vec<u8>, DumpError> {
        let acc = &self.accumulation;
        let mut raw: Vec<u8> = Vec::with_capacity((acc.accum.len() + acc.features.len()) * 16);
        for v in acc.accum.iter().chain(&acc.features) {
            for x in v {
                raw.extend_from_slice(&x.to_le_bytes());
            }
        }
        let payload = zstd::bulk::compress(&raw, ZSTD_LEVEL)
            .map_err(|e| DumpError::Corrupt(format!("compressing: {e}")))?;
        let mut out = Vec::with_capacity(payload.len() + self.project.len() + 128);
        out.extend_from_slice(MAGIC);
        for v in [
            VERSION,
            acc.size.0,
            acc.size.1,
            acc.layers,
            acc.samples,
            self.frame,
        ] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        let tile = acc.tile.map_or([0; 9], |t| {
            let (r, c) = (t.tile.render, t.tile.core);
            [
                1, r.x, r.y, t.image.0, t.image.1, c.x, c.y, c.width, c.height,
            ]
        });
        for v in tile {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&self.hash.to_le_bytes());
        out.extend_from_slice(&(self.ranges.len() as u32).to_le_bytes());
        for r in &self.ranges {
            out.extend_from_slice(&r.start.to_le_bytes());
            out.extend_from_slice(&r.end.to_le_bytes());
        }
        out.extend_from_slice(&(self.project.len() as u32).to_le_bytes());
        out.extend_from_slice(self.project.as_bytes());
        out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        out.extend_from_slice(&payload);
        Ok(out)
    }

    /// Reads a dump from its bytes; `with_sums` false skips the payload (an empty
    /// accumulation with the header's numbers).
    pub fn decode(bytes: &[u8], with_sums: bool) -> Result<Self, DumpError> {
        if bytes.get(..8) != Some(MAGIC.as_slice()) {
            return Err(DumpError::NotADump);
        }
        let mut at = 8;
        let version = le_u32(bytes, &mut at)?;
        if version == 0 || version > VERSION {
            return Err(DumpError::Version(version));
        }
        let width = le_u32(bytes, &mut at)?;
        let height = le_u32(bytes, &mut at)?;
        let layers = le_u32(bytes, &mut at)?;
        let samples = le_u32(bytes, &mut at)?;
        let frame = le_u32(bytes, &mut at)?;
        let mut tile = None;
        if version >= 2 {
            let mut v = [0; 9];
            for x in &mut v {
                *x = le_u32(bytes, &mut at)?;
            }
            if v[0] == 1 {
                tile = Some(Placement {
                    tile: Tile {
                        render: Rect::new(v[1], v[2], width, height),
                        core: Rect::new(v[5], v[6], v[7], v[8]),
                    },
                    image: (v[3], v[4]),
                });
            }
        }
        let hash = le_u64(bytes, &mut at)?;
        let count = le_u32(bytes, &mut at)?;
        if count as usize > bytes.len() / 8 {
            return Err(DumpError::Corrupt("too many sample ranges".into()));
        }
        let mut ranges = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let start = le_u32(bytes, &mut at)?;
            let end = le_u32(bytes, &mut at)?;
            ranges.push(start..end);
        }
        let in_ranges: u64 = ranges
            .iter()
            .map(|r| u64::from(r.end.saturating_sub(r.start)))
            .sum();
        if in_ranges != u64::from(samples) {
            return Err(DumpError::Corrupt(format!(
                "{samples} samples but ranges of {in_ranges}"
            )));
        }
        let len = le_u32(bytes, &mut at)? as usize;
        let project = bytes
            .get(at..at + len)
            .ok_or_else(|| DumpError::Corrupt("cut off".into()))?;
        let project = String::from_utf8(project.to_vec())
            .map_err(|_| DumpError::Corrupt("project text isn't UTF-8".into()))?;
        at += len;
        let mut accumulation = Accumulation {
            tile,
            size: (width, height),
            layers,
            samples,
            accum: Vec::new(),
            features: Vec::new(),
        };
        if with_sums {
            let len = le_u64(bytes, &mut at)? as usize;
            let payload = bytes
                .get(at..at.saturating_add(len))
                .ok_or_else(|| DumpError::Corrupt("cut off".into()))?;
            let pixels = width as usize * height as usize;
            let vec4s = pixels * (layers as usize + FEATURE_VEC4S);
            let mut raw = Vec::with_capacity(vec4s * 16);
            zstd::stream::read::Decoder::new(payload)
                .and_then(|mut d| d.read_to_end(&mut raw))
                .map_err(|e| DumpError::Corrupt(format!("decompressing: {e}")))?;
            if raw.len() != vec4s * 16 {
                return Err(DumpError::Corrupt(format!(
                    "{} bytes of sums for {width}×{height}×{layers}",
                    raw.len()
                )));
            }
            let mut values = raw.as_chunks::<16>().0.iter().map(|c| {
                let f = |i: usize| f32::from_le_bytes(c[i * 4..i * 4 + 4].try_into().expect("4"));
                [f(0), f(1), f(2), f(3)]
            });
            accumulation.accum = values.by_ref().take(pixels * layers as usize).collect();
            accumulation.features = values.collect();
        }
        Ok(Self {
            hash,
            frame,
            ranges,
            project,
            accumulation,
        })
    }

    /// Writes the dump to `path` (through `<path>.part`, so a cut-off write never replaces a
    /// good dump).
    pub fn write(&self, path: &Path) -> Result<(), DumpError> {
        let bytes = self.encode()?;
        let mut part = path.as_os_str().to_owned();
        part.push(".part");
        let part = PathBuf::from(part);
        let io = |source| DumpError::Io {
            path: path.to_owned(),
            source,
        };
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        std::fs::write(&part, bytes).map_err(io)?;
        std::fs::rename(&part, path).map_err(io)
    }

    /// Reads the dump at `path` (`with_sums` false: the header only).
    pub fn read(path: &Path, with_sums: bool) -> Result<Self, DumpError> {
        let bytes = std::fs::read(path).map_err(|source| DumpError::Io {
            path: path.to_owned(),
            source,
        })?;
        Self::decode(&bytes, with_sums)
    }

    /// Sums `dumps` into one: all of the same project hash, frame, size and layers, with no
    /// sample index in two of them. The project text is the first dump's.
    pub fn merge(dumps: Vec<Dump>) -> Result<Dump, DumpError> {
        let mut dumps = dumps.into_iter();
        let mut sum = dumps
            .next()
            .ok_or(DumpError::Corrupt("nothing to merge".into()))?;
        for d in dumps {
            if d.hash != sum.hash {
                return Err(DumpError::Mismatch("project settings"));
            }
            if d.frame != sum.frame {
                return Err(DumpError::Mismatch("frame"));
            }
            for a in &sum.ranges {
                for b in &d.ranges {
                    if a.start < b.end && b.start < a.end {
                        return Err(DumpError::Overlap(a.clone(), b.clone()));
                    }
                }
            }
            sum.accumulation.add(&d.accumulation)?;
            sum.ranges.extend(d.ranges);
        }
        sum.ranges.sort_by_key(|r| r.start);
        // Adjacent ranges join (64..128 after 0..64 is 0..128).
        let mut joined: Vec<Range<u32>> = Vec::with_capacity(sum.ranges.len());
        for r in sum.ranges.drain(..) {
            match joined.last_mut() {
                Some(last) if last.end == r.start => last.end = r.end,
                _ => joined.push(r),
            }
        }
        sum.ranges = joined;
        Ok(sum)
    }
}

/// The ranges of a dump of `samples` passes from sample index `start` on (one range).
pub fn one_range(start: u32, samples: u32) -> Vec<Range<u32>> {
    vec![Range {
        start,
        end: start + samples,
    }]
}

/// 64-bit FNV-1a: a hash that stays the same across builds and machines (for
/// [`Dump::hash`]).
pub fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dump(samples: Range<u32>, value: f32) -> Dump {
        let size = (3, 2);
        let pixels = 6;
        let n = (samples.end - samples.start) as f32;
        Dump {
            hash: 42,
            frame: 7,
            ranges: vec![samples.clone()],
            project: "[engine]\nspp = 64\n".into(),
            accumulation: Accumulation {
                tile: None,
                size,
                layers: 1,
                samples: samples.end - samples.start,
                accum: (0..pixels)
                    .map(|i| [value * n, i as f32 * n, 0.5 * n, n])
                    .collect(),
                features: (0..pixels * 2).map(|i| [i as f32, 1.0, 2.0, n]).collect(),
            },
        }
    }

    #[test]
    fn tiles_round_trip_and_version_one_still_reads() {
        let mut d = dump(0..8, 0.5);
        d.accumulation.tile = Some(Placement {
            tile: Tile {
                render: Rect::new(10, 20, 3, 2),
                core: Rect::new(11, 20, 2, 2),
            },
            image: (64, 48),
        });
        assert!(d.accumulation.is_consistent());
        let back = Dump::decode(&d.encode().unwrap(), true).unwrap();
        assert_eq!(back, d);
        // Version 1: no tile fields.
        let mut plain = dump(0..8, 0.5);
        let mut bytes = plain.encode().unwrap();
        bytes[8..12].copy_from_slice(&1u32.to_le_bytes());
        bytes.drain(32..68);
        plain.accumulation.tile = None;
        assert_eq!(Dump::decode(&bytes, true).unwrap(), plain);
    }

    #[test]
    fn dumps_round_trip_through_bytes() {
        let d = dump(0..64, 0.25);
        let bytes = d.encode().unwrap();
        assert_eq!(&bytes[..8], MAGIC);
        assert_eq!(Dump::decode(&bytes, true).unwrap(), d);
        let header = Dump::decode(&bytes, false).unwrap();
        assert_eq!(header.ranges, d.ranges);
        assert_eq!(header.project, d.project);
        assert!(header.accumulation.accum.is_empty());
        assert!(matches!(
            Dump::decode(b"notadump", true),
            Err(DumpError::NotADump)
        ));
        assert!(matches!(
            Dump::decode(&bytes[..bytes.len() - 3], true),
            Err(DumpError::Corrupt(_))
        ));
        let mut newer = bytes.clone();
        newer[8] = 9;
        assert!(matches!(
            Dump::decode(&newer, true),
            Err(DumpError::Version(9))
        ));
    }

    #[test]
    fn merging_adds_sums_and_refuses_other_renders() {
        let a = dump(0..64, 0.25);
        let b = dump(64..128, 0.75);
        let m = Dump::merge(vec![b.clone(), a.clone()]).unwrap();
        assert_eq!(m.ranges, one_range(0, 128));
        assert_eq!(m.samples(), 128);
        assert_eq!(m.next_sample(), Some(128));
        // Means: (0.75·64 + 0.25·64) / 128 = 0.5.
        let input = m
            .accumulation
            .denoise_input(&Look::default(), Stamp::default());
        assert!((input.color[0][0] - 0.5).abs() < 1e-6);
        assert!((input.color[2][1] - 2.0).abs() < 1e-6);
        assert!(m.accumulation.is_consistent());

        let gap = Dump::merge(vec![a.clone(), dump(1000..1064, 0.5)]).unwrap();
        assert_eq!(gap.ranges, vec![0..64, 1000..1064]);
        assert_eq!(
            gap.next_sample(),
            None,
            "a merged dump with a gap can't continue"
        );

        assert!(matches!(
            Dump::merge(vec![a.clone(), dump(32..96, 0.5)]),
            Err(DumpError::Overlap(..))
        ));
        let mut other = b.clone();
        other.hash = 1;
        assert!(matches!(
            Dump::merge(vec![a.clone(), other]),
            Err(DumpError::Mismatch(_))
        ));
        let mut frame = b.clone();
        frame.frame = 8;
        assert!(Dump::merge(vec![a.clone(), frame]).is_err());
        let mut small = b.clone();
        small.accumulation.size = (2, 3);
        assert!(Dump::merge(vec![a.clone(), small]).is_err());
        let mut tile = b;
        tile.accumulation.tile = Some(Placement {
            tile: Tile {
                render: Rect::new(4, 0, 3, 2),
                core: Rect::new(5, 0, 2, 2),
            },
            image: (8, 2),
        });
        assert!(matches!(
            Dump::merge(vec![a, tile]),
            Err(DumpError::Mismatch("tile"))
        ));
    }

    #[test]
    fn files_are_written_whole() {
        let dir = std::env::temp_dir().join(format!("aktis-dump-{}", std::process::id()));
        let path = dir.join("sub").join("0001.dump");
        let d = dump(0..16, 1.0);
        d.write(&path).unwrap();
        assert_eq!(Dump::read(&path, true).unwrap(), d);
        assert!(!path.with_extension("dump.part").exists());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_ne!(fnv1a(b"a"), fnv1a(b"b"));
    }
}
