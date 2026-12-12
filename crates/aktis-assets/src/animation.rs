//! Animated textures (M20 task 2): the `animation` section of a texture's `.png.mcmeta`,
//! which frame shows at a given game tick, and every frame's mip chain, so the engines can
//! upload a layer again when its frame changes.
//!
//! Timing follows the game's documented `.mcmeta` rules (the Minecraft wiki's "Resource
//! pack" page): frames advance on whole ticks, 20 per second; `frametime` (default 1) is
//! the ticks a frame shows; `frames` lists frame indices (or `{index, time}`) in play order,
//! all frames of the image in order when missing; `interpolate` blends towards the next
//! frame within a frame's ticks. Frames are cut left to right, then top to bottom; their
//! size is `width` × `height`, a square of the image's smaller side by default.

use std::borrow::Cow;
use std::collections::BTreeMap;

use crate::texture::{Frame, Image, MipFilter};

/// Game ticks per second: animated textures advance on whole ticks.
pub const TICKS_PER_SECOND: f64 = 20.0;

/// The game tick at `time` seconds (0 for negative, NaN or infinite times). Exact frame
/// times (`n / fps`) never land just below a tick.
pub fn tick_at(time: f64) -> u64 {
    if time.is_finite() && time > 0.0 {
        (time * TICKS_PER_SECOND + 1e-6).floor() as u64
    } else {
        0
    }
}

/// The `animation` section of a `.png.mcmeta`.
#[derive(Debug, Clone, serde::Deserialize)]
pub(crate) struct AnimationMeta {
    #[serde(default)]
    frames: Vec<FrameRef>,
    width: Option<u32>,
    height: Option<u32>,
    frametime: Option<f64>,
    #[serde(default)]
    interpolate: bool,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(untagged)]
enum FrameRef {
    Index(u32),
    Timed { index: u32, time: Option<f64> },
}

impl FrameRef {
    fn index(&self) -> u32 {
        match self {
            Self::Index(i) | Self::Timed { index: i, .. } => *i,
        }
    }
}

/// A frame time in ticks: rounded, at least 1.
fn ticks(t: f64) -> u32 {
    if t.is_finite() {
        t.round().clamp(1.0, f64::from(u32::MAX)) as u32
    } else {
        1
    }
}

/// The parsed `.png.mcmeta` of a texture.
#[derive(Debug, Clone, serde::Deserialize)]
pub(crate) struct TextureMeta {
    pub(crate) animation: Option<AnimationMeta>,
}

impl AnimationMeta {
    /// Frame size in a `width`×`height` image; `None` if a frame doesn't fit.
    fn frame_size(&self, width: u32, height: u32) -> Option<(u32, u32)> {
        let side = width.min(height);
        let fw = self.width.unwrap_or(side);
        let fh = self.height.unwrap_or(side);
        (fw > 0 && fh > 0 && fw <= width && fh <= height).then_some((fw, fh))
    }

    /// Frames in the image.
    fn frame_count(&self, width: u32, height: u32) -> u32 {
        self.frame_size(width, height)
            .map_or(0, |(fw, fh)| (width / fw) * (height / fh))
    }

    /// Where frame `index` sits in a `width`×`height` image; `None` outside it.
    pub(crate) fn rect(&self, width: u32, height: u32, index: u32) -> Option<Frame> {
        let (fw, fh) = self.frame_size(width, height)?;
        let cols = width / fw;
        let (x, y) = ((index % cols) * fw, (index / cols) * fh);
        (y + fh <= height).then_some(Frame {
            x,
            y,
            w: fw,
            h: fh,
            image_w: width,
        })
    }

    /// The first frame shown (`frames[0]`, else 0).
    pub(crate) fn first_index(&self) -> u32 {
        self.frames.first().map_or(0, FrameRef::index)
    }
}

/// Which frame shows at a tick, and how far it has blended towards the next one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FrameState {
    /// Frame index in the image.
    pub frame: u32,
    /// Frame blended in (`interpolate`); equal to `frame` when nothing blends.
    pub next: u32,
    /// Ticks into the frame when blending (`next` weighs `step / steps`); 0 otherwise.
    pub step: u32,
    /// Ticks the frame shows (at least 1).
    pub steps: u32,
}

impl FrameState {
    /// Whether two frames are mixed.
    pub fn blends(&self) -> bool {
        self.step > 0 && self.next != self.frame
    }
}

/// A texture's play order: frame indices and their ticks.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Timeline {
    entries: Vec<(u32, u32)>,
    total: u64,
    interpolate: bool,
}

impl Timeline {
    /// The play order of a `width`×`height` image. `None` when nothing changes (fewer than
    /// two entries, or one frame repeated). Entries naming a frame outside the image are
    /// dropped (logged against `name`).
    pub(crate) fn new(meta: &AnimationMeta, width: u32, height: u32, name: &str) -> Option<Self> {
        let count = meta.frame_count(width, height);
        let default = meta.frametime.map_or(1, ticks);
        let entries: Vec<(u32, u32)> = if meta.frames.is_empty() {
            (0..count).map(|i| (i, default)).collect()
        } else {
            meta.frames
                .iter()
                .filter_map(|f| {
                    let index = f.index();
                    if index >= count {
                        log::warn!("texture {name}: animation frame {index} isn't in the image");
                        return None;
                    }
                    let time = match f {
                        FrameRef::Timed { time: Some(t), .. } => ticks(*t),
                        _ => default,
                    };
                    Some((index, time))
                })
                .collect()
        };
        if entries.len() < 2 || entries.iter().all(|e| e.0 == entries[0].0) {
            return None;
        }
        let total = entries.iter().map(|e| u64::from(e.1)).sum();
        Some(Self {
            entries,
            total,
            interpolate: meta.interpolate,
        })
    }

    /// The frame at `tick`.
    pub(crate) fn state(&self, tick: u64) -> FrameState {
        let mut at = tick % self.total;
        for (i, &(frame, time)) in self.entries.iter().enumerate() {
            if at < u64::from(time) {
                let next = self.entries[(i + 1) % self.entries.len()].0;
                let step = at as u32;
                return if self.interpolate && next != frame && step > 0 {
                    FrameState {
                        frame,
                        next,
                        step,
                        steps: time,
                    }
                } else {
                    FrameState {
                        frame,
                        next: frame,
                        step: 0,
                        steps: time,
                    }
                };
            }
            at -= u64::from(time);
        }
        unreachable!("tick % total lies inside the entries")
    }

    /// The frame indices used, in order, once each.
    pub(crate) fn indices(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self.entries.iter().map(|e| e.0).collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

/// Which of a layer's arrays an animation writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextureMap {
    /// The colour array.
    Albedo,
    /// The LabPBR `_n` array.
    Normal,
    /// The LabPBR `_s` array.
    Specular,
}

/// One animated layer of one array.
#[derive(Debug, Clone)]
struct Entry {
    layer: u32,
    map: TextureMap,
    timeline: Timeline,
    /// Each used frame's mip chain at the layer size (levels as in the array).
    frames: BTreeMap<u32, Vec<Vec<u8>>>,
}

/// Every animated layer of a [`crate::TextureArray`] (albedo and LabPBR maps), with each
/// frame's mips at the array's layer size. Empty when nothing animates.
#[derive(Debug, Default, Clone)]
pub struct TextureAnimations {
    size: u32,
    entries: Vec<Entry>,
}

impl TextureAnimations {
    pub(crate) fn new(size: u32) -> Self {
        Self {
            size,
            entries: Vec::new(),
        }
    }

    /// Adds an animated layer from the frames `cut` gives (frame index → image of any size;
    /// a frame it can't give is skipped, and the layer only animates with two or more).
    pub(crate) fn push(
        &mut self,
        layer: u32,
        map: TextureMap,
        timeline: Timeline,
        filter: MipFilter,
        mut cut: impl FnMut(u32) -> Option<Image>,
    ) {
        let frames: BTreeMap<u32, Vec<Vec<u8>>> = timeline
            .indices()
            .into_iter()
            .filter_map(|i| Some((i, frame_mips(cut(i)?, self.size, filter))))
            .collect();
        // Frames that failed fall back to dropping the animation (a missing frame would
        // otherwise leave a hole in the timing).
        if frames.len() != timeline.indices().len() {
            log::warn!("animated layer {layer}: a frame couldn't be cut; it stays still");
            return;
        }
        self.entries.push(Entry {
            layer,
            map,
            timeline,
            frames,
        });
    }

    /// Number of animated layers (each array counted on its own).
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether nothing animates.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Layer size in pixels (the array's).
    pub fn size(&self) -> u32 {
        self.size
    }

    /// The layer and array animation `i` writes.
    pub fn target(&self, i: usize) -> (u32, TextureMap) {
        let e = &self.entries[i];
        (e.layer, e.map)
    }

    /// Animation `i`'s frame at game tick `tick` (see [`tick_at`]).
    pub fn state(&self, i: usize, tick: u64) -> FrameState {
        self.entries[i].timeline.state(tick)
    }

    /// Animation `i`'s texels for `state` at mip `level`: `(size >> level)²` RGBA8 texels,
    /// rows top to bottom, encoded as the array stores them. A blend mixes the two frames'
    /// mips per byte.
    pub fn texels(&self, i: usize, state: FrameState, level: u32) -> Cow<'_, [u8]> {
        let e = &self.entries[i];
        let get = |f: u32| -> &[u8] {
            e.frames
                .get(&f)
                .or_else(|| e.frames.values().next())
                .map_or(&[][..], |m| m[level as usize].as_slice())
        };
        let a = get(state.frame);
        if !state.blends() {
            return Cow::Borrowed(a);
        }
        let b = get(state.next);
        let (w, n) = (state.step, state.steps.max(1));
        Cow::Owned(
            a.iter()
                .zip(b)
                .map(|(&x, &y)| {
                    ((u32::from(x) * (n - w) + u32::from(y) * w + n / 2) / n).min(255) as u8
                })
                .collect(),
        )
    }

    /// Bytes of the stored frames.
    pub fn bytes(&self) -> u64 {
        self.entries
            .iter()
            .flat_map(|e| e.frames.values())
            .flatten()
            .map(|l| l.len() as u64)
            .sum()
    }
}

/// A frame's mip chain at a `size` px layer, made exactly as the array's own layers.
fn frame_mips(img: Image, size: u32, filter: MipFilter) -> Vec<Vec<u8>> {
    let mut level = img.fit(size, filter);
    let mut out = Vec::new();
    loop {
        out.push(level.rgba.clone());
        if level.width <= 1 {
            return out;
        }
        level = level.downsample_with(filter);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(json: &str) -> AnimationMeta {
        serde_json::from_str(json).unwrap()
    }

    fn timeline(json: &str, w: u32, h: u32) -> Option<Timeline> {
        Timeline::new(&meta(json), w, h, "test")
    }

    fn frames_at(t: &Timeline, ticks: std::ops::Range<u64>) -> Vec<u32> {
        ticks.map(|k| t.state(k).frame).collect()
    }

    #[test]
    fn ticks_follow_the_clock() {
        assert_eq!(tick_at(0.0), 0);
        assert_eq!(tick_at(-1.0), 0);
        assert_eq!(tick_at(f64::NAN), 0);
        assert_eq!(tick_at(0.049), 0);
        assert_eq!(tick_at(0.05), 1);
        // 30 fps: frame 3 is exactly tick 2, frame 4 still tick 2.
        assert_eq!(tick_at(3.0 / 30.0), 2);
        assert_eq!(tick_at(4.0 / 30.0), 2);
        assert_eq!(tick_at(10.0), 200);
    }

    #[test]
    fn frames_play_in_order_with_their_times() {
        // A strip of 3 frames, frametime 2: 0 0 1 1 2 2, then again.
        let t = timeline(r#"{"frametime":2}"#, 16, 48).unwrap();
        assert_eq!(frames_at(&t, 0..8), [0, 0, 1, 1, 2, 2, 0, 0]);
        // An explicit order with one timed frame.
        let t = timeline(r#"{"frames":[{"index":2,"time":3},0,1]}"#, 16, 48).unwrap();
        assert_eq!(frames_at(&t, 0..6), [2, 2, 2, 0, 1, 2]);
        // Frames read across rows: a 2×2 grid of 16 px frames.
        let m = meta(r#"{"width":16,"height":16}"#);
        assert_eq!(m.rect(32, 32, 3).map(|f| (f.x, f.y)), Some((16, 16)));
        assert_eq!(m.rect(32, 32, 4), None);
        // Non-square frames from width/height.
        let m = meta(r#"{"width":8,"height":4}"#);
        assert_eq!(m.frame_count(16, 16), 8);
    }

    #[test]
    fn still_and_broken_animations_are_none() {
        assert_eq!(timeline("{}", 16, 16), None, "one frame");
        assert_eq!(timeline(r#"{"frames":[1,1,1]}"#, 16, 32), None);
        // Indices outside the image are dropped; what's left must still change.
        assert_eq!(timeline(r#"{"frames":[0,7]}"#, 16, 32), None);
        let t = timeline(r#"{"frames":[0,7,1]}"#, 16, 32).unwrap();
        assert_eq!(frames_at(&t, 0..2), [0, 1]);
        // Times below a tick count as one.
        let t = timeline(r#"{"frametime":0}"#, 16, 32).unwrap();
        assert_eq!(frames_at(&t, 0..2), [0, 1]);
    }

    #[test]
    fn interpolation_blends_within_a_frame() {
        let t = timeline(r#"{"frametime":4,"interpolate":true}"#, 16, 32).unwrap();
        let s = t.state(0);
        assert!(!s.blends(), "a frame starts unblended: {s:?}");
        let s = t.state(3);
        assert_eq!((s.frame, s.next, s.step, s.steps), (0, 1, 3, 4));
        let s = t.state(6);
        assert_eq!(
            (s.frame, s.next, s.step),
            (1, 0, 2),
            "the last frame blends back"
        );

        let mut anims = TextureAnimations::new(1);
        let solid = |v: u8| Image {
            width: 1,
            height: 1,
            rgba: vec![v; 4],
        };
        anims.push(
            0,
            TextureMap::Albedo,
            t,
            |t| t[0],
            |i| Some(solid(i as u8 * 200)),
        );
        assert_eq!(anims.len(), 1);
        assert_eq!(&*anims.texels(0, anims.state(0, 0), 0), &[0; 4]);
        assert_eq!(&*anims.texels(0, anims.state(0, 2), 0), &[100; 4]);
        assert_eq!(&*anims.texels(0, anims.state(0, 3), 0), &[150; 4]);
        assert_eq!(&*anims.texels(0, anims.state(0, 4), 0), &[200; 4]);
    }
}
