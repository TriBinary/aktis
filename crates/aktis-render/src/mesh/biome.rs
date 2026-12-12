//! Biome tints for meshing (M10 task 3): each biome's colours for the grid's biome table,
//! and the blend that averages them over a square around each block, as the game's
//! "Biome blend" setting does.
//!
//! The blend of a block at `(x, y, z)` with radius `r` is the plain average (integer sRGB,
//! as the game) of the colour of every column `(x + dx, z + dz)`, `|dx|, |dz| ≤ r`, at the
//! same height; columns without biome data (outside the loaded chunks) are left out. Grass
//! takes each column's own modifier (swamp patches by position). A [`Blender`] builds one
//! summed-area table per section, height and colour kind, so a block costs O(1) whatever
//! the radius.

use std::collections::HashMap;

use aktis_assets::{BiomeColors, BiomeTints};
use aktis_world::{BiomeId, Biomes, BlockGrid, PLAINS};
use glam::IVec3;

use super::tint::TintKind;

/// The colours of every biome in a grid's biome table, and the blend radius.
#[derive(Debug, Clone, PartialEq)]
pub struct BiomeTinting {
    /// Colours by [`BiomeId`].
    tints: Vec<BiomeTints>,
    radius: u8,
}

impl BiomeTinting {
    /// Largest blend radius (the game's setting goes to 7).
    pub const MAX_RADIUS: u8 = 7;

    /// The colours of every biome in `biomes` from `colors`, blended over `radius` blocks
    /// (clamped to [`Self::MAX_RADIUS`]; 0 = hard edges). Biomes `colors` doesn't know
    /// read as plains (logged).
    pub fn new(colors: &BiomeColors, biomes: &Biomes, radius: u8) -> Self {
        let tints = biomes
            .iter()
            .map(|(_, name)| {
                if colors.info(name).is_none() && !colors.is_empty() {
                    log::warn!("biome {name} unknown; it uses plains colours");
                }
                colors.tints(name)
            })
            .collect();
        Self {
            tints,
            radius: radius.min(Self::MAX_RADIUS),
        }
    }

    /// Number of biomes (the grid's table).
    pub fn biome_count(&self) -> usize {
        self.tints.len()
    }

    /// The blend radius.
    pub fn radius(&self) -> u8 {
        self.radius
    }

    /// The colours of biome `id` (plains' for an id outside the table).
    pub fn tints(&self, id: BiomeId) -> &BiomeTints {
        self.tints
            .get(usize::from(id))
            .unwrap_or(&self.tints[usize::from(PLAINS)])
    }

    /// The unblended colour of `kind` in biome `id` at column `(x, z)`.
    pub fn color(&self, kind: TintKind, id: BiomeId, x: i32, z: i32) -> [u8; 3] {
        let t = self.tints(id);
        match kind {
            TintKind::Grass => t.grass_at(x, z),
            TintKind::Foliage => t.foliage,
            TintKind::DryFoliage => t.dry_foliage,
            TintKind::Water => t.water,
            TintKind::Fixed(c) => c,
        }
    }
}

/// Blended tints for the blocks of one section.
pub(crate) struct Blender<'a> {
    tinting: Option<&'a BiomeTinting>,
    grid: &'a BlockGrid,
    base: IVec3,
    /// Summed-area tables by (height, kind index): `(n + 1)²` sums of r, g, b and count.
    layers: HashMap<(i32, u8), Vec<[u32; 4]>>,
}

impl<'a> Blender<'a> {
    /// A blender for the section at `key`; without `tinting` every tint is plains'.
    pub(crate) fn new(tinting: Option<&'a BiomeTinting>, grid: &'a BlockGrid, key: IVec3) -> Self {
        Self {
            tinting,
            grid,
            base: key * 16,
            layers: HashMap::new(),
        }
    }

    /// The tint of `kind` for the block at `pos` (inside this section).
    pub(crate) fn tint(&mut self, kind: TintKind, pos: IVec3) -> [u8; 3] {
        let Some(tinting) = self.tinting else {
            return kind.plains();
        };
        let k = match kind {
            TintKind::Fixed(c) => return c,
            TintKind::Grass => 0,
            TintKind::Foliage => 1,
            TintKind::DryFoliage => 2,
            TintKind::Water => 3,
        };
        let r = i32::from(tinting.radius);
        let n = (16 + 2 * r) as usize;
        let (grid, base) = (self.grid, self.base);
        let sat = self.layers.entry((pos.y, k)).or_insert_with(|| {
            let w = n + 1;
            let mut sat = vec![[0u32; 4]; w * w];
            for j in 0..n {
                for i in 0..n {
                    let (x, z) = (base.x - r + i as i32, base.z - r + j as i32);
                    let cell = match grid.biome(IVec3::new(x, pos.y, z)) {
                        Some(b) => {
                            let c = tinting.color(kind, b, x, z);
                            [u32::from(c[0]), u32::from(c[1]), u32::from(c[2]), 1]
                        }
                        None => [0; 4],
                    };
                    let (up, left, diag) =
                        (sat[j * w + i + 1], sat[(j + 1) * w + i], sat[j * w + i]);
                    sat[(j + 1) * w + i + 1] =
                        std::array::from_fn(|c| cell[c] + up[c] + left[c] - diag[c]);
                }
            }
            sat
        });
        let w = n + 1;
        // Window columns lx..=lx + 2r in table coordinates (the table starts r before the
        // section).
        let (x0, z0) = ((pos.x - base.x) as usize, (pos.z - base.z) as usize);
        let (x1, z1) = (x0 + 2 * r as usize + 1, z0 + 2 * r as usize + 1);
        let sum: [u32; 4] = std::array::from_fn(|c| {
            sat[z1 * w + x1][c] + sat[z0 * w + x0][c] - sat[z0 * w + x1][c] - sat[z1 * w + x0][c]
        });
        if sum[3] == 0 {
            return tinting.color(kind, PLAINS, pos.x, pos.z);
        }
        std::array::from_fn(|c| (sum[c] / sum[3]) as u8)
    }
}
