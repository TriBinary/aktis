//! Sky maps (M12): a sky stored as an equirectangular image of linear radiance
//! ([`EnvMap`]), sampled per direction. Solid and gradient skies are small maps built here
//! (task 4); image skies (HDRIs, skyboxes) become maps when loaded (tasks 2 and 3), in the
//! map's own frame: [`map_rotation`] turns world directions into it. [`EnvCdf`] picks
//! directions in proportion to an image sky's brightness (importance sampling).

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use aktis_scene::{GradientStop, MapProjection, SkyMap};
use glam::{Mat3, Vec3};

use super::{equirect_dir, equirect_uv};

/// Rows of a gradient sky's map: one per 0.7° of elevation.
pub const GRADIENT_ROWS: u32 = 256;
/// Widest image sky kept (texels); wider images are box-filtered down on load.
pub const MAX_MAP_WIDTH: u32 = 8192;
/// Widest table [`EnvCdf`] builds (the map is box-filtered down to it).
pub const CDF_MAX_WIDTH: u32 = 512;

/// Why an image sky can't be loaded.
#[derive(Debug, thiserror::Error)]
pub enum SkyMapError {
    /// The file couldn't be read.
    #[error("can't read {path}: {source}")]
    Io {
        /// The file.
        path: String,
        /// What went wrong.
        source: std::io::Error,
    },
    /// The file isn't an image the `image` crate decodes.
    #[error("{path} isn't a readable image: {source}")]
    Decode {
        /// The file.
        path: String,
        /// What went wrong.
        source: image::ImageError,
    },
    /// Wrong shape for the projection.
    #[error("{0}")]
    Shape(String),
}

/// A world equirectangular map of linear RGB radiance (see [`super::equirect_uv`]: the
/// centre column looks north, `v` = 0 is straight up), rows top to bottom.
#[derive(Debug, Clone, PartialEq)]
pub struct EnvMap {
    /// Unique per map built (engines re-upload when it changes).
    pub id: u64,
    /// Width and height in texels.
    pub size: (u32, u32),
    /// `size.0 × size.1` texels, row by row.
    pub texels: Vec<Vec3>,
}

fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl EnvMap {
    /// A map of `size` texels (row by row). `texels.len()` must be `size.0 × size.1`.
    pub fn new(size: (u32, u32), texels: Vec<Vec3>) -> Self {
        assert_eq!(texels.len(), (size.0 * size.1) as usize, "map size");
        Self {
            id: next_id(),
            size,
            texels,
        }
    }

    /// One colour everywhere (a 1×1 map).
    pub fn solid(color: Vec3) -> Self {
        Self::new((1, 1), vec![color.max(Vec3::ZERO)])
    }

    /// A gradient by elevation: one column of [`GRADIENT_ROWS`] texels, each the gradient at
    /// its centre's elevation (`stops` sorted by elevation).
    pub fn gradient(stops: &[GradientStop]) -> Self {
        let texels = (0..GRADIENT_ROWS)
            .map(|row| {
                let v = (row as f32 + 0.5) / GRADIENT_ROWS as f32;
                gradient_color(stops, 90.0 - v * 180.0)
            })
            .collect();
        Self::new((1, GRADIENT_ROWS), texels)
    }

    /// Radiance in unit world direction `dir`: bilinear between texel centres, repeating
    /// round the horizon and clamped at the poles, as the shaders' sampler does.
    pub fn sample(&self, dir: Vec3) -> Vec3 {
        let (u, v) = equirect_uv(dir);
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let x = u * w - 0.5;
        let y = (v * h - 0.5).clamp(0.0, h - 1.0);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let col = |i: f32| (i as i64).rem_euclid(self.size.0 as i64) as usize;
        let row = |j: f32| (j as i64).clamp(0, self.size.1 as i64 - 1) as usize;
        let t = |i: f32, j: f32| self.texels[row(j) * self.size.0 as usize + col(i)];
        let top = t(x0, y0).lerp(t(x0 + 1.0, y0), fx);
        let bottom = t(x0, y0 + 1.0).lerp(t(x0 + 1.0, y0 + 1.0), fx);
        top.lerp(bottom, fy)
    }

    /// The map resampled to `size` (box-filtered when smaller), for previews and caps.
    pub fn resized(&self, size: (u32, u32)) -> Self {
        if size == self.size {
            return self.clone();
        }
        let (w, h) = size;
        let (sx, sy) = (
            self.size.0.div_ceil(w).max(1),
            self.size.1.div_ceil(h).max(1),
        );
        let texels = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .map(|(x, y)| {
                // Average a block of source texels round this texel's centre direction.
                let mut sum = Vec3::ZERO;
                for j in 0..sy {
                    for i in 0..sx {
                        let u = (x as f32 + (i as f32 + 0.5) / sx as f32) / w as f32;
                        let v = (y as f32 + (j as f32 + 0.5) / sy as f32) / h as f32;
                        sum += self.sample(equirect_dir(u, v));
                    }
                }
                sum / (sx * sy) as f32
            })
            .collect();
        Self::new(size, texels)
    }
}

/// The gradient's colour at `elevation` degrees: linear between the two stops around it,
/// the first stop's colour below it and the last's above (`stops` sorted by elevation, at
/// least one).
pub fn gradient_color(stops: &[GradientStop], elevation: f32) -> Vec3 {
    let Some(first) = stops.first() else {
        return Vec3::ZERO;
    };
    if elevation <= first.elevation {
        return first.color;
    }
    for pair in stops.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if elevation <= b.elevation {
            let span = b.elevation - a.elevation;
            let f = if span > 0.0 {
                (elevation - a.elevation) / span
            } else {
                1.0
            };
            return a.color.lerp(b.color, f);
        }
    }
    stops.last().map_or(Vec3::ZERO, |s| s.color)
}

/// Loads an image sky from `path` in the map's frame (`projection` as in [`SkyMap`]): HDR and
/// EXR as stored (linear), other formats (PNG) as sRGB, decoded to linear. Equirectangular
/// images are kept as they are, up to [`MAX_MAP_WIDTH`]; angular maps are resampled to an
/// equirectangular map twice as wide as the disc.
pub fn load_map(path: &Path, projection: MapProjection) -> Result<EnvMap, SkyMapError> {
    let (size, texels) = load_linear(path)?;
    from_texels(size, texels, projection)
}

/// Loads six skybox faces (in `aktis_scene::SKYBOX_FACES` order) into an equirectangular map
/// in the sky's frame, four times as wide as a face (at most [`MAX_MAP_WIDTH`]). The faces
/// must be square and the same size.
pub fn load_skybox(paths: [&Path; 6]) -> Result<EnvMap, SkyMapError> {
    let mut faces = Vec::with_capacity(6);
    for path in paths {
        let (size, texels) = load_linear(path)?;
        faces.push(EnvMap::new(size, texels));
    }
    let faces: [EnvMap; 6] = faces.try_into().expect("six faces");
    from_faces(&faces)
}

/// A skybox's equirectangular map from its six decoded faces (see [`load_skybox`]).
pub fn from_faces(faces: &[EnvMap; 6]) -> Result<EnvMap, SkyMapError> {
    let side = faces[0].size.0;
    if faces.iter().any(|f| f.size != (side, side)) || side == 0 {
        return Err(SkyMapError::Shape(
            "skybox faces must be square and the same size".to_owned(),
        ));
    }
    let w = (side * 4).min(MAX_MAP_WIDTH);
    let size = (w, w / 2);
    let texels = (0..size.1)
        .flat_map(|y| (0..size.0).map(move |x| (x, y)))
        .map(|(x, y)| {
            let dir = super::equirect_dir(
                (x as f32 + 0.5) / size.0 as f32,
                (y as f32 + 0.5) / size.1 as f32,
            );
            let (face, u, v) = skybox_uv(dir);
            sample_clamped(&faces[face], u, v)
        })
        .collect();
    Ok(EnvMap::new(size, texels))
}

/// Each face's (forward, right, up) axes, seen from inside the cube, in
/// `aktis_scene::SKYBOX_FACES` order.
const FACE_AXES: [(Vec3, Vec3, Vec3); 6] = [
    (Vec3::X, Vec3::Z, Vec3::Y),
    (Vec3::NEG_X, Vec3::NEG_Z, Vec3::Y),
    (Vec3::Y, Vec3::X, Vec3::Z),
    (Vec3::NEG_Y, Vec3::X, Vec3::NEG_Z),
    (Vec3::Z, Vec3::NEG_X, Vec3::Y),
    (Vec3::NEG_Z, Vec3::X, Vec3::Y),
];

/// The skybox face unit `dir` (sky frame) falls on and its 0–1 image coordinates (`v` down).
pub fn skybox_uv(dir: Vec3) -> (usize, f32, f32) {
    let a = dir.abs();
    let face = if a.x >= a.y && a.x >= a.z {
        if dir.x > 0.0 { 0 } else { 1 }
    } else if a.y >= a.z {
        if dir.y > 0.0 { 2 } else { 3 }
    } else if dir.z > 0.0 {
        4
    } else {
        5
    };
    let (forward, right, up) = FACE_AXES[face];
    let p = dir / dir.dot(forward);
    (face, 0.5 + 0.5 * p.dot(right), 0.5 - 0.5 * p.dot(up))
}

/// Bilinear lookup at 0–1 image coordinates, clamped at the edges.
fn sample_clamped(img: &EnvMap, u: f32, v: f32) -> Vec3 {
    let (w, h) = (img.size.0 as i64, img.size.1 as i64);
    let fetch = |x: i64, y: i64| img.texels[(y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) as usize];
    let (fx, fy) = (u * w as f32 - 0.5, v * h as f32 - 0.5);
    let (x0, y0) = (fx.floor(), fy.floor());
    let (tx, ty) = (fx - x0, fy - y0);
    let (x0, y0) = (x0 as i64, y0 as i64);
    let top = fetch(x0, y0).lerp(fetch(x0 + 1, y0), tx);
    let bottom = fetch(x0, y0 + 1).lerp(fetch(x0 + 1, y0 + 1), tx);
    top.lerp(bottom, ty)
}

/// Decodes an image to linear RGB: HDR and EXR as stored, other formats as sRGB.
fn load_linear(path: &Path) -> Result<((u32, u32), Vec<Vec3>), SkyMapError> {
    let shown = path.display().to_string();
    let bytes = std::fs::read(path).map_err(|source| SkyMapError::Io {
        path: shown.clone(),
        source,
    })?;
    let img = image::load_from_memory(&bytes).map_err(|source| SkyMapError::Decode {
        path: shown.clone(),
        source,
    })?;
    let linear = matches!(
        img.color(),
        image::ColorType::Rgb32F | image::ColorType::Rgba32F
    );
    let rgb = img.to_rgb32f();
    let (w, h) = rgb.dimensions();
    let texels: Vec<Vec3> = rgb
        .pixels()
        .map(|p| {
            let c = Vec3::from(p.0);
            if linear {
                c.max(Vec3::ZERO)
            } else {
                Vec3::new(
                    srgb_to_linear(c.x),
                    srgb_to_linear(c.y),
                    srgb_to_linear(c.z),
                )
            }
        })
        .collect();
    Ok(((w, h), texels))
}

/// An image sky from decoded linear texels (see [`load_map`]).
pub fn from_texels(
    size: (u32, u32),
    texels: Vec<Vec3>,
    projection: MapProjection,
) -> Result<EnvMap, SkyMapError> {
    if size.0 == 0 || size.1 == 0 {
        return Err(SkyMapError::Shape("the image is empty".to_owned()));
    }
    let image = EnvMap::new(size, texels);
    let map = match projection {
        MapProjection::Equirectangular => image,
        MapProjection::Angular => {
            let side = size.0.min(size.1).min(MAX_MAP_WIDTH / 2);
            angular_to_equirect(&image, (side * 2, side))
        }
    };
    Ok(if map.size.0 > MAX_MAP_WIDTH {
        let h = (map.size.1 as u64 * u64::from(MAX_MAP_WIDTH) / map.size.0 as u64).max(1);
        map.resized((MAX_MAP_WIDTH, h as u32))
    } else {
        map
    })
}

/// sRGB-encoded 0–1 → linear.
fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Where unit `dir` (map frame) lands in an angular map, in 0–1 image coordinates (`v` down):
/// the centre looks north (−z), up is +y, east (+x) to the right, and the distance from the
/// centre is the angle from north over π (the rim is straight south).
pub fn angular_uv(dir: Vec3) -> (f32, f32) {
    let side = (dir.x * dir.x + dir.y * dir.y).sqrt();
    let r = if side > 1e-6 {
        (-dir.z).clamp(-1.0, 1.0).acos() / std::f32::consts::PI / side
    } else {
        0.0
    };
    (0.5 + 0.5 * dir.x * r, 0.5 - 0.5 * dir.y * r)
}

/// Resamples an angular map (whole image = the disc) to an equirectangular map of `size`,
/// bilinear, each texel at its centre's direction.
fn angular_to_equirect(src: &EnvMap, size: (u32, u32)) -> EnvMap {
    let (w, h) = size;
    let texels = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .map(|(x, y)| {
            let dir = super::equirect_dir((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
            let (u, v) = angular_uv(dir);
            sample_clamped(src, u, v)
        })
        .collect();
    EnvMap::new(size, texels)
}

/// World → map frame for an image sky: the inverse of turning the map by `yaw` (clockwise
/// from above), `pitch` (its centre up) and `roll` (about its centre), then mirrored left to
/// right. Orthogonal, so its transpose maps back.
pub fn map_rotation(map: &SkyMap) -> Mat3 {
    let to_world = Mat3::from_rotation_y(-map.yaw.to_radians())
        * Mat3::from_rotation_x(map.pitch.to_radians())
        * Mat3::from_rotation_z(-map.roll.to_radians());
    let mirror = if map.mirror {
        Mat3::from_diagonal(Vec3::new(-1.0, 1.0, 1.0))
    } else {
        Mat3::IDENTITY
    };
    mirror * to_world.transpose()
}

/// Importance-sampling table for a sky map: a direction is picked with probability
/// proportional to the map's luminance (each texel's brightest neighbour, see
/// [`EnvCdf::build`]) × the texel's solid angle, on a grid of at most
/// [`CDF_MAX_WIDTH`] columns. `data` holds `size.1` rows of per-row cumulative
/// distributions (each texel the total up to and including it, the last 1) and then one row
/// with the cumulative distribution over rows; the shader reads the same table
/// (`sample_env`, `env_pdf` in `trace.wgsl`).
#[derive(Debug, Clone, PartialEq)]
pub struct EnvCdf {
    /// Grid columns and rows (the texture is one row taller).
    pub size: (u32, u32),
    /// `size.0 × (size.1 + 1)` values, row by row.
    pub data: Vec<f32>,
    /// The [`EnvMap::id`] it was built from.
    pub map: u64,
}

impl EnvCdf {
    /// The table for `map`, `None` if it is black.
    pub fn build(map: &EnvMap) -> Option<Self> {
        let grid = if map.size.0 > CDF_MAX_WIDTH {
            let h = (map.size.1 as u64 * u64::from(CDF_MAX_WIDTH) / map.size.0 as u64).max(1);
            map.resized((CDF_MAX_WIDTH, h as u32))
        } else {
            map.clone()
        };
        let (w, h) = grid.size;
        // The marginal row needs h ≤ w texels.
        let (w, h, grid) = if h > w {
            (w, w, grid.resized((w, w)))
        } else {
            (w, h, grid)
        };
        // Each texel weighs as its brightest neighbour: the map is filtered bilinearly, so a
        // bright texel shows half a texel into its neighbours, which must be picked often
        // enough not to give fireflies there.
        let lum: Vec<f32> = grid.texels.iter().map(|&c| luminance(c).max(0.0)).collect();
        let weight = |x: u32, y: u32| {
            let mut m = 0.0f32;
            for dy in -1i64..=1 {
                let yy = (i64::from(y) + dy).clamp(0, i64::from(h) - 1) as u32;
                for dx in -1i64..=1 {
                    let xx = (i64::from(x) + dx).rem_euclid(i64::from(w)) as u32;
                    m = m.max(lum[(yy * w + xx) as usize]);
                }
            }
            m
        };
        let mut data = vec![0.0f32; (w * (h + 1)) as usize];
        let mut row_sums = vec![0.0f64; h as usize];
        for y in 0..h {
            let sin = (std::f32::consts::PI * (y as f32 + 0.5) / h as f32).sin();
            let row = &mut data[(y * w) as usize..((y + 1) * w) as usize];
            let mut sum = 0.0f64;
            for (x, out) in row.iter_mut().enumerate() {
                sum += f64::from(weight(x as u32, y) * sin);
                *out = sum as f32;
            }
            row_sums[y as usize] = sum;
            normalise(row, sum);
        }
        let total: f64 = row_sums.iter().sum();
        if total <= 0.0 || !total.is_finite() {
            return None;
        }
        let marginal = &mut data[(h * w) as usize..((h + 1) * w) as usize];
        let mut acc = 0.0f64;
        for (y, s) in row_sums.iter().enumerate() {
            acc += s;
            marginal[y] = acc as f32;
        }
        normalise(&mut marginal[..h as usize], total);
        // Unused texels of the marginal row stay at 1, past every lookup.
        marginal[h as usize..].fill(1.0);
        Some(Self {
            size: (w, h),
            data,
            map: map.id,
        })
    }

    fn at(&self, x: u32, row: u32) -> f32 {
        self.data[(row * self.size.0 + x) as usize]
    }

    /// Probability of texel `x` in `row` (`row` = `size.1`: of row `x`).
    fn step(&self, x: u32, row: u32) -> f32 {
        let lo = if x > 0 { self.at(x - 1, row) } else { 0.0 };
        self.at(x, row) - lo
    }

    /// First index in `0..n` whose cumulative value exceeds `u`.
    fn find(&self, row: u32, n: u32, u: f32) -> u32 {
        let (mut lo, mut hi) = (0, n - 1);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.at(mid, row) > u {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        lo
    }

    /// A map-frame direction from four uniform numbers in [0, 1), and its density per
    /// steradian (the shader's `sample_env`).
    pub fn sample(&self, r: [f32; 4]) -> (Vec3, f32) {
        let (w, h) = self.size;
        let y = self.find(h, h, r[0]);
        let x = self.find(y, w, r[1]);
        let u = (x as f32 + r[2]) / w as f32;
        let v = (y as f32 + r[3]) / h as f32;
        let dir = super::equirect_dir(u, v);
        (dir, self.texel_pdf(x, y, v))
    }

    /// Density per steradian of picking map-frame direction `dir` (the shader's `env_pdf`).
    pub fn pdf(&self, dir: Vec3) -> f32 {
        let (u, v) = super::equirect_uv(dir);
        let (w, h) = self.size;
        let x = ((u * w as f32) as u32).min(w - 1);
        let y = ((v * h as f32) as u32).min(h - 1);
        self.texel_pdf(x, y, v)
    }

    fn texel_pdf(&self, x: u32, y: u32, v: f32) -> f32 {
        let (w, h) = self.size;
        let p = self.step(y, h) * self.step(x, y);
        let sin = (v * std::f32::consts::PI).sin();
        if sin <= 0.0 {
            return 0.0;
        }
        p * (w * h) as f32 / (2.0 * std::f32::consts::PI * std::f32::consts::PI * sin)
    }
}

fn normalise(values: &mut [f32], total: f64) {
    if total > 0.0 {
        for v in values.iter_mut() {
            *v = (f64::from(*v) / total) as f32;
        }
        if let Some(last) = values.last_mut() {
            *last = 1.0;
        }
    }
}

/// Rec. 709 luminance of linear RGB.
pub fn luminance(c: Vec3) -> f32 {
    c.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}
