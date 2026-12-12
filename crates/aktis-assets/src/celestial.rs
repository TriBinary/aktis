//! Sky textures for the path tracer: the moon's phases (M12 task 10) and the cloud map
//! (M12 task 8), read from the asset stack like every other texture (so a resource pack's
//! wins over the jar's).

use image::RgbaImage;

use crate::AssetStack;

/// The 26.x moon textures under `environment/celestial/moon/`, in phase order (0 full …
/// 4 new … 7 waxing gibbous, Minecraft's `moonPhase`).
pub const MOON_PHASE_FILES: [&str; 8] = [
    "full_moon",
    "waning_gibbous",
    "third_quarter",
    "waning_crescent",
    "new_moon",
    "waxing_crescent",
    "first_quarter",
    "waxing_gibbous",
];

const MOON_DIR: &str = "assets/minecraft/textures/environment/celestial/moon";
const MOON_GRID: &str = "assets/minecraft/textures/environment/moon_phases.png";

/// The moon's eight phase images (RGBA8, sRGB; black or transparent around the moon).
#[derive(Debug, Clone, PartialEq)]
pub struct MoonPhases {
    /// One image per phase, in [`MOON_PHASE_FILES`] order.
    pub phases: Vec<RgbaImage>,
}

impl MoonPhases {
    /// Reads them: the eight 26.x files, else the older `environment/moon_phases.png` (a
    /// 4 × 2 grid, phase 0 top left, row by row). `None` when neither is complete.
    pub fn load(stack: &AssetStack) -> Option<Self> {
        let image = |path: &str| -> Option<RgbaImage> {
            let bytes = stack.read(path).ok()?;
            match image::load_from_memory(&bytes) {
                Ok(img) => Some(img.to_rgba8()),
                Err(e) => {
                    log::warn!("{path}: {e}");
                    None
                }
            }
        };
        let files: Option<Vec<_>> = MOON_PHASE_FILES
            .iter()
            .map(|name| image(&format!("{MOON_DIR}/{name}.png")))
            .collect();
        if let Some(phases) = files {
            return Some(Self { phases });
        }
        let grid = image(MOON_GRID);
        let found = grid.as_ref().and_then(Self::from_grid);
        if found.is_none() {
            log::warn!("moon phase textures not found; the path tracer draws a plain moon");
        }
        found
    }

    /// Cuts a 4 × 2 grid of phases (phase 0 top left, row by row); `None` for an image
    /// smaller than 4 × 2.
    pub fn from_grid(grid: &RgbaImage) -> Option<Self> {
        let (w, h) = (grid.width() / 4, grid.height() / 2);
        if w == 0 || h == 0 {
            return None;
        }
        let phases = (0..8)
            .map(|i| image::imageops::crop_imm(grid, (i % 4) * w, (i / 4) * h, w, h).to_image())
            .collect();
        Some(Self { phases })
    }

    /// The image of `phase` (taken modulo 8).
    pub fn phase(&self, phase: u8) -> &RgbaImage {
        &self.phases[usize::from(phase) % self.phases.len()]
    }
}

/// The game's cloud texture.
pub const CLOUDS_TEXTURE: &str = "assets/minecraft/textures/environment/clouds.png";

/// The cloud layer's map: which texels of `environment/clouds.png` are cloud (alpha at
/// least 128; the game's are fully opaque or fully clear).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudMap {
    /// Texels across (x) and down (z).
    pub size: (u32, u32),
    /// One byte per texel, rows top to bottom: 255 = cloud, 0 = clear.
    pub cells: Vec<u8>,
}

impl Default for CloudMap {
    /// One clear texel: no clouds.
    fn default() -> Self {
        Self {
            size: (1, 1),
            cells: vec![0],
        }
    }
}

impl CloudMap {
    /// Reads [`CLOUDS_TEXTURE`]; `None` (logged) when it is missing or unreadable.
    pub fn load(stack: &AssetStack) -> Option<Self> {
        let bytes = stack.read(CLOUDS_TEXTURE).ok()?;
        match image::load_from_memory(&bytes) {
            Ok(img) => Some(Self::from_image(&img.to_rgba8())),
            Err(e) => {
                log::warn!("{CLOUDS_TEXTURE}: {e}");
                None
            }
        }
    }

    /// The map of an RGBA image (an empty image gives one clear texel).
    pub fn from_image(img: &RgbaImage) -> Self {
        if img.width() == 0 || img.height() == 0 {
            return Self::default();
        }
        Self {
            size: img.dimensions(),
            cells: img
                .pixels()
                .map(|p| if p[3] >= 128 { 255 } else { 0 })
                .collect(),
        }
    }

    /// Whether texel `(x, z)` is cloud; the map repeats in both directions.
    pub fn is_cloud(&self, x: i64, z: i64) -> bool {
        let (w, h) = (i64::from(self.size.0), i64::from(self.size.1));
        let i = z.rem_euclid(h) * w + x.rem_euclid(w);
        self.cells[i as usize] != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AssetSource;
    use image::Rgba;

    /// A self-cleaning folder resource pack.
    struct Pack(std::path::PathBuf);

    impl Pack {
        fn new(tag: &str) -> Self {
            let p =
                std::env::temp_dir().join(format!("aktis-celestial-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            std::fs::write(p.join("pack.mcmeta"), br#"{"pack":{"description":"t"}}"#).unwrap();
            Self(p)
        }

        fn png(&self, rel: &str, img: &RgbaImage) {
            let path = self.0.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            img.save(path).unwrap();
        }

        fn stack(&self) -> AssetStack {
            let mut s = AssetStack::new();
            s.push(AssetSource::ResourcePack(self.0.clone())).unwrap();
            s
        }
    }

    impl Drop for Pack {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A grid whose cell `i` is filled with grey level `10 · i`.
    fn grid(cell: u32) -> RgbaImage {
        RgbaImage::from_fn(4 * cell, 2 * cell, |x, y| {
            let i = (y / cell) * 4 + x / cell;
            Rgba([10 * i as u8, 0, 0, 255])
        })
    }

    #[test]
    fn the_old_grid_is_cut_row_by_row() {
        let pack = Pack::new("grid");
        pack.png(MOON_GRID, &grid(8));
        let moon = MoonPhases::load(&pack.stack()).unwrap();
        assert_eq!(moon.phases.len(), 8);
        for p in 0..8u8 {
            let img = moon.phase(p);
            assert_eq!(img.dimensions(), (8, 8));
            assert_eq!(img.get_pixel(3, 5)[0], 10 * p, "phase {p}");
        }
        assert_eq!(moon.phase(9), moon.phase(1));
        assert!(MoonPhases::from_grid(&RgbaImage::new(3, 2)).is_none());
    }

    #[test]
    fn the_new_files_win_and_need_all_eight() {
        let pack = Pack::new("files");
        pack.png(MOON_GRID, &grid(4));
        let one = |p: u8| RgbaImage::from_pixel(16, 16, Rgba([200, p, 0, 255]));
        // Seven of eight: the grid is used.
        for (p, name) in MOON_PHASE_FILES.iter().enumerate().take(7) {
            pack.png(&format!("{MOON_DIR}/{name}.png"), &one(p as u8));
        }
        assert_eq!(MoonPhases::load(&pack.stack()).unwrap().phase(0).width(), 4);
        pack.png(&format!("{MOON_DIR}/{}.png", MOON_PHASE_FILES[7]), &one(7));
        let moon = MoonPhases::load(&pack.stack()).unwrap();
        for p in 0..8u8 {
            assert_eq!(moon.phase(p).get_pixel(0, 0)[1], p);
        }
    }

    #[test]
    fn the_cloud_map_reads_alpha_and_repeats() {
        let pack = Pack::new("clouds");
        let img = RgbaImage::from_fn(4, 2, |x, y| {
            Rgba([
                255,
                255,
                255,
                if (x, y) == (1, 0) || (x, y) == (3, 1) {
                    255
                } else {
                    40
                },
            ])
        });
        pack.png(CLOUDS_TEXTURE, &img);
        let map = CloudMap::load(&pack.stack()).unwrap();
        assert_eq!(map.size, (4, 2));
        assert!(map.is_cloud(1, 0) && map.is_cloud(3, 1));
        assert!(!map.is_cloud(0, 0) && !map.is_cloud(1, 1));
        assert!(
            map.is_cloud(5, 2) && map.is_cloud(-1, -1),
            "repeats both ways"
        );
        assert!(CloudMap::load(&Pack::new("noclouds").stack()).is_none());
        assert_eq!(CloudMap::from_image(&RgbaImage::new(0, 0)).cells, vec![0]);
    }

    #[test]
    fn no_moon_is_none() {
        assert!(MoonPhases::load(&Pack::new("none").stack()).is_none());
    }
}
