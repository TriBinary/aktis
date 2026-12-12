//! Minecraft world loading for Aktis.
//!
//! Responsibilities (see `docs/subsystems/world.md`):
//! - Open a Java Edition save folder and read `level.dat` (name, version, spawn).
//! - Read region (`.mca`) files and decode chunk sections into block states.
//! - Expose a selected box of the world to the renderers as a [`BlockGrid`], with the
//!   block and sky light the game saved ([`Light`]).
//! - Read the biomes of those sections ([`BiomeMap`]).
//! - Read the player's saved position and look ([`Player`]).
//! - Notice the game saving chunks ([`RegionWatcher`]) or holding the world open
//!   ([`session_locked`]), and read changed chunks again ([`World::reload_chunks`]).
//! - Read the entities of that box: data-driven ones (paintings, item frames, displays) and,
//!   since M17, armor stands, the common mobs and the save's players.
//! - Read whole regions as top-down columns for the chunk map ([`map::MapRegion`], M18).
//! - Load free-shape selections ([`ChunkSet`], [`World::load_only`], M18).
//! - Read structure files (`.nbt`, `.schem`, `.litematic`) as a world of their own
//!   ([`structure::load_structure`], M18), lit with [`light_level`].
//! - Read the block entities that need their NBT to be drawn (signs, banners, heads, pots),
//!   with their styled text ([`TextSpan`]).

mod biome;
mod block_entities;
mod chunks;
mod datapacks;
mod emission;
mod entities;
mod grid;
pub mod legacy;
mod level;
mod light;
mod living;
mod load;
pub mod lod;
pub mod map;
mod maps;
mod pick;
mod player;
mod region;
mod rings;
pub mod structure;
mod text;
mod watch;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub use biome::{BiomeId, BiomeMap, BiomeSection, Biomes, PLAINS};
pub use block_entities::{
    Banner, BannerLayer, BlockEntity, BlockEntityKind, DecoratedPot, Profile, Sign, SignText, Skull,
};
pub use chunks::ChunkSet;
pub use emission::light_level;
pub use entities::{
    Billboard, BlockDisplay, Display, Entity, EntityKind, EntityStats, ItemBlockData, ItemDisplay,
    ItemFrame, ItemStack, Painting, PaintingRef, TextAlign, TextDisplay,
};
pub use grid::{AIR, BlockGrid, BlockId, BlockStates, Section};
pub use level::{ANVIL, LevelInfo, MC_REGION};
pub use light::{ChunkLight, Light, LightData, Nibbles, SectionLight};
pub use living::{ArmorStand, Equipment, Mob, MobKind, PlayerData, Pose};
pub use load::LoadStats;
pub use maps::{MAP_SIZE, MapPicture, read_map};
pub use pick::{BlockHit, is_unseen};
pub use player::Player;
pub use rings::cumulative;
pub use text::{TextSpan, TextStyle, parse_color, plain_text, read_component};
pub use watch::{RegionWatcher, session_locked};

/// A block state such as `minecraft:oak_stairs[facing=north,half=bottom]`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlockState {
    /// Block identifier, e.g. `minecraft:oak_stairs`.
    pub name: String,
    /// Block state properties, sorted by key.
    pub properties: BTreeMap<String, String>,
}

impl BlockState {
    /// A state without properties.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            properties: BTreeMap::new(),
        }
    }

    /// Adds a property (builder style).
    pub fn with(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.properties.insert(key.into(), value.into());
        self
    }
}

impl std::fmt::Display for BlockState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)?;
        if !self.properties.is_empty() {
            let props: Vec<String> = self
                .properties
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect();
            write!(f, "[{}]", props.join(","))?;
        }
        Ok(())
    }
}

/// Inclusive block-coordinate box selecting the part of the world to render.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    /// Minimum corner (x, y, z).
    pub min: glam::IVec3,
    /// Maximum corner (x, y, z).
    pub max: glam::IVec3,
}

impl Selection {
    /// Box from two corners in any order.
    pub fn new(a: glam::IVec3, b: glam::IVec3) -> Self {
        Self {
            min: a.min(b),
            max: a.max(b),
        }
    }

    /// Whole chunks within `radius` chunks of the chunk containing `center`
    /// (`(2r+1)²` chunks), from `min_y` to `max_y` inclusive.
    pub fn around(center: glam::IVec3, radius: i32, min_y: i32, max_y: i32) -> Self {
        let r = radius.max(0);
        let (cx, cz) = (center.x.div_euclid(16), center.z.div_euclid(16));
        Self::new(
            glam::IVec3::new((cx - r) * 16, min_y, (cz - r) * 16),
            glam::IVec3::new((cx + r) * 16 + 15, max_y, (cz + r) * 16 + 15),
        )
    }

    /// Whether `pos` is inside the box.
    pub fn contains(&self, pos: glam::IVec3) -> bool {
        pos.cmpge(self.min).all() && pos.cmple(self.max).all()
    }

    /// Size in blocks.
    pub fn size(&self) -> glam::IVec3 {
        self.max - self.min + glam::IVec3::ONE
    }

    /// Chunk coordinates `(x, z)` overlapping the box, row by row.
    pub fn chunks(&self) -> impl Iterator<Item = (i32, i32)> + use<> {
        let (x0, x1) = (self.min.x.div_euclid(16), self.max.x.div_euclid(16));
        let (z0, z1) = (self.min.z.div_euclid(16), self.max.z.div_euclid(16));
        (z0..=z1).flat_map(move |z| (x0..=x1).map(move |x| (x, z)))
    }
}

/// A world dimension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dimension {
    /// `minecraft:overworld`
    Overworld,
    /// `minecraft:the_nether`
    Nether,
    /// `minecraft:the_end`
    End,
}

impl Dimension {
    /// Namespaced id, e.g. `minecraft:overworld`.
    pub fn id(self) -> &'static str {
        match self {
            Self::Overworld => "minecraft:overworld",
            Self::Nether => "minecraft:the_nether",
            Self::End => "minecraft:the_end",
        }
    }

    /// Region folders to try, newest layout first: 26.x `dimensions/minecraft/<name>/region`,
    /// then the older `region`, `DIM-1/region`, `DIM1/region`.
    fn region_dirs(self, root: &Path) -> [PathBuf; 2] {
        let (new, old) = match self {
            Self::Overworld => ("overworld", "region"),
            Self::Nether => ("the_nether", "DIM-1/region"),
            Self::End => ("the_end", "DIM1/region"),
        };
        [
            root.join("dimensions")
                .join("minecraft")
                .join(new)
                .join("region"),
            old.split('/').fold(root.to_path_buf(), |p, c| p.join(c)),
        ]
    }
}

/// Errors produced while loading a world.
#[derive(Debug, thiserror::Error)]
pub enum WorldError {
    /// The folder does not look like a Minecraft save (no `level.dat`).
    #[error("not a Minecraft world: {0}")]
    NotAWorld(PathBuf),
    /// `level.dat` or chunk NBT could not be decoded.
    #[error("invalid NBT in {0}: {1}")]
    Nbt(String, #[source] fastnbt::error::Error),
    /// The dimension has no region folder.
    #[error("dimension {0} has no region files")]
    NoDimension(&'static str),
    /// More distinct block states than a [`BlockId`] can index.
    #[error("too many distinct block states (more than {max})")]
    TooManyStates {
        /// Maximum supported.
        max: usize,
    },
    /// Filesystem error.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// A grid moved to another selection ([`World::move_area`], M22 task 1).
#[derive(Debug)]
pub struct MovedArea {
    /// The moved grid.
    pub grid: BlockGrid,
    /// The chunks the new selection added, read from the save (sorted).
    pub entering: Vec<(i32, i32)>,
    /// What reading them found.
    pub stats: LoadStats,
}

/// Handle to an opened Minecraft save folder.
#[derive(Debug)]
pub struct World {
    root: PathBuf,
    info: LevelInfo,
}

impl World {
    /// Opens a save folder and reads `level.dat`.
    pub fn open(root: impl AsRef<Path>) -> Result<Self, WorldError> {
        let root = root.as_ref().to_path_buf();
        let level_dat = root.join("level.dat");
        if !level_dat.is_file() {
            return Err(WorldError::NotAWorld(root));
        }
        let info = LevelInfo::read(&level_dat)?;
        log::info!(
            "opened world `{}` ({}, data version {:?})",
            info.name,
            info.version_name.as_deref().unwrap_or("unknown version"),
            info.data_version
        );
        Ok(Self { root, info })
    }

    /// Root folder of the save.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Data from `level.dat`.
    pub fn info(&self) -> &LevelInfo {
        &self.info
    }

    /// The player's saved position and look: `level.dat` `Data.Player`, else the newest
    /// player file (`players/data/*.dat` in 26.x, `playerdata/*.dat` before). Read on each
    /// call (the game may have saved since [`Self::open`]).
    pub fn player(&self) -> Result<Option<Player>, WorldError> {
        player::read(&self.root)
    }

    /// Watches the region files of `selection`'s chunks in `dim` (see [`RegionWatcher`]).
    /// A dimension without a region folder yet watches where the game would create it.
    pub fn watch(&self, dim: Dimension, selection: &Selection) -> RegionWatcher {
        let dir = self
            .region_dir(dim)
            .unwrap_or_else(|| dim.region_dirs(&self.root)[0].clone());
        RegionWatcher::new(dir, selection)
    }

    /// Reads `chunks` of `dim` again into `grid` (after the game saved them): their old
    /// blocks, light and biomes are replaced; chunks outside the grid's selection are
    /// ignored. Existing block-state and biome ids stay valid.
    pub fn reload_chunks(
        &self,
        dim: Dimension,
        grid: &mut BlockGrid,
        chunks: &[(i32, i32)],
    ) -> Result<LoadStats, WorldError> {
        match self.region_dir(dim) {
            Some(dir) => load::reload(&dir, grid, chunks),
            None => {
                for &(cx, cz) in chunks {
                    grid.clear_chunk(cx, cz);
                }
                Ok(LoadStats {
                    missing: chunks.len(),
                    ..LoadStats::default()
                })
            }
        }
    }

    /// `far` moved to `area` around the detail grid `detail` it had (M22 task 1): chunks
    /// keeping or coarsening their level come from its columns, chunks the old detail area
    /// held from `detail`'s blocks, and only the rest is read. New ids are interned into
    /// `states` and `biomes`. Returns the far terrain and how many chunks were read.
    pub fn move_far(
        &self,
        dim: Dimension,
        far: &lod::FarTerrain,
        area: lod::FarArea,
        detail: &BlockGrid,
        states: &mut BlockStates,
        biomes: &mut Biomes,
    ) -> Result<(lod::FarTerrain, usize), WorldError> {
        let dir = self.region_dir(dim);
        lod::moved(dir.as_deref(), far, area, detail, states, biomes)
    }

    /// `grid` moved to `selection` (M22 task 1): the chunks both cover keep what they have
    /// ([`BlockGrid::moved`]) and only the chunks `selection` adds are read.
    pub fn move_area(
        &self,
        dim: Dimension,
        grid: &BlockGrid,
        selection: Selection,
    ) -> Result<MovedArea, WorldError> {
        let old = grid
            .selection()
            .chunks()
            .collect::<std::collections::HashSet<_>>();
        let entering: Vec<(i32, i32)> = {
            let mut e: Vec<_> = selection.chunks().filter(|c| !old.contains(c)).collect();
            e.sort_unstable();
            e
        };
        let mut moved = grid.moved(selection);
        let stats = self.reload_chunks(dim, &mut moved, &entering)?;
        Ok(MovedArea {
            grid: moved,
            entering,
            stats,
        })
    }

    /// Region folder of `dim`, if it exists (new layout preferred).
    pub fn region_dir(&self, dim: Dimension) -> Option<PathBuf> {
        dim.region_dirs(&self.root).into_iter().find(|d| d.is_dir())
    }

    /// Entity region folder of `dim` (`entities`, next to its region folder), if it exists.
    pub fn entity_dir(&self, dim: Dimension) -> Option<PathBuf> {
        self.region_dir(dim)
            .map(|r| r.with_file_name("entities"))
            .filter(|d| d.is_dir())
    }

    /// Reads the supported entities (paintings, item frames, glow item frames, block, item and
    /// text displays; since M17 armor stands and the mobs of [`MobKind`]) whose position is
    /// inside `selection`, and the pictures of framed maps ([`ItemStack::map`], from the
    /// save's map files). Painting variants the save's enabled datapacks define are resolved
    /// into [`PaintingRef::Inline`]. A dimension without an entity folder has no entities,
    /// unless the save is older than 20w45a: its entities are read from the chunks (M18
    /// task 7; saves without a data version, before 1.9, too). Unreadable chunks and entities are counted in [`EntityStats`].
    pub fn load_entities(
        &self,
        dim: Dimension,
        selection: &Selection,
    ) -> Result<(Vec<Entity>, EntityStats), WorldError> {
        let in_chunks = self
            .info
            .data_version
            .is_none_or(|v| v < legacy::ENTITY_FILES);
        let dir = self
            .entity_dir(dim)
            .or_else(|| self.region_dir(dim).filter(|_| in_chunks));
        self.entities_from(dir, |dir| entities::load(dir, selection))
    }

    /// [`Self::load_entities`] reading only the entity chunks `chunks` (the chunks an area
    /// that moves takes in, M22 task 1); entities outside `selection` are left out.
    pub fn load_entities_in(
        &self,
        dim: Dimension,
        selection: &Selection,
        chunks: &[(i32, i32)],
    ) -> Result<(Vec<Entity>, EntityStats), WorldError> {
        let in_chunks = self
            .info
            .data_version
            .is_none_or(|v| v < legacy::ENTITY_FILES);
        let dir = self
            .entity_dir(dim)
            .or_else(|| self.region_dir(dim).filter(|_| in_chunks));
        self.entities_from(dir, |dir| {
            entities::load_in(dir, selection, chunks.iter().copied())
        })
    }

    fn entities_from(
        &self,
        dir: Option<PathBuf>,
        read: impl FnOnce(&Path) -> Result<(Vec<Entity>, EntityStats), WorldError>,
    ) -> Result<(Vec<Entity>, EntityStats), WorldError> {
        match dir {
            Some(dir) => {
                let (mut entities, mut stats) = read(&dir)?;
                stats.maps = maps::attach(&self.root, &mut entities);
                self.resolve_paintings(&mut entities);
                Ok((entities, stats))
            }
            None => Ok((Vec::new(), EntityStats::default())),
        }
    }

    /// Replaces painting variant ids that the save's datapacks define with the variant.
    fn resolve_paintings(&self, entities: &mut [Entity]) {
        let has_ids = entities.iter().any(|e| {
            matches!(&e.kind, EntityKind::Painting(p) if matches!(p.variant, Some(PaintingRef::Id(_))))
        });
        if !has_ids {
            return;
        }
        let level = player::decode::<fastnbt::Value>(&self.root.join("level.dat")).ok();
        let packs = datapacks::enabled(&self.root, level.as_ref());
        if packs.is_empty() {
            return;
        }
        let variants = datapacks::painting_variants(&packs);
        for e in entities {
            if let EntityKind::Painting(p) = &mut e.kind
                && let Some(PaintingRef::Id(id)) = &p.variant
            {
                let key = if id.contains(':') {
                    id.clone()
                } else {
                    format!("minecraft:{id}")
                };
                if let Some(v) = variants.get(&key) {
                    p.variant = Some(PaintingRef::Inline(v.clone()));
                }
            }
        }
    }

    /// The save's players in `dim` standing inside `selection` (M17): `level.dat`'s
    /// `Data.Player` and every player file, once per UUID, as [`EntityKind::Player`]
    /// entities. Unreadable files are logged and skipped.
    pub fn load_players(&self, dim: Dimension, selection: &Selection) -> Vec<Entity> {
        player::load_players(&self.root, dim, selection)
    }

    /// Chunks saved around the chunk `center` (chunk x, z), by Chebyshev distance: element
    /// `d` counts the chunks `d` chunks away, for `d` in `0..=radius`. Reads only region
    /// headers (4 KiB per region file), so chunks that aren't fully generated count too.
    /// [`cumulative`] turns it into chunks per radius.
    pub fn chunk_rings(
        &self,
        dim: Dimension,
        center: (i32, i32),
        radius: i32,
    ) -> Result<Vec<u64>, WorldError> {
        let dir = self
            .region_dir(dim)
            .ok_or(WorldError::NoDimension(dim.id()))?;
        rings::chunk_rings(&dir, center, radius)
    }

    /// Reads the far terrain of `area` in `dim` (M8 task 4): one [`lod::Column`] per far
    /// column of every saved, fully generated chunk, interning the blocks into `states` and
    /// the column biomes into `biomes` (pass the detail grid's tables so ids are shared).
    /// `progress(done, total)` is called after each group of regions.
    pub fn load_far(
        &self,
        dim: Dimension,
        area: &lod::FarArea,
        states: &mut BlockStates,
        biomes: &mut Biomes,
        progress: impl FnMut(usize, usize),
    ) -> Result<(lod::FarTerrain, lod::FarStats), WorldError> {
        let dir = self
            .region_dir(dim)
            .ok_or(WorldError::NoDimension(dim.id()))?;
        lod::load(&dir, area, None, states, biomes, progress)
    }

    /// `far` with `chunks` of `dim` read again after the game saved them (M22 task 5): the
    /// far area's other chunks are kept as they are; chunks outside it or in its detail
    /// set are ignored. New block states and biomes are interned into `states` and
    /// `biomes` (a caller that can't take new ids compares their lengths).
    pub fn reload_far(
        &self,
        dim: Dimension,
        far: &lod::FarTerrain,
        chunks: &[(i32, i32)],
        states: &mut BlockStates,
        biomes: &mut Biomes,
    ) -> Result<lod::FarTerrain, WorldError> {
        match self.region_dir(dim) {
            Some(dir) => lod::reload(&dir, far, chunks, states, biomes),
            None => Ok(far.clone()),
        }
    }

    /// [`Self::load_far`] around a detail chunk set (M18 task 2): `detail`'s chunks are left
    /// out of `area` and recorded in the far terrain ([`lod::FarTerrain::in_detail`]).
    pub fn load_far_around(
        &self,
        dim: Dimension,
        area: &lod::FarArea,
        detail: &ChunkSet,
        states: &mut BlockStates,
        biomes: &mut Biomes,
        progress: impl FnMut(usize, usize),
    ) -> Result<(lod::FarTerrain, lod::FarStats), WorldError> {
        let dir = self
            .region_dir(dim)
            .ok_or(WorldError::NoDimension(dim.id()))?;
        lod::load(&dir, area, Some(detail), states, biomes, progress)
    }

    /// How many of `set`'s chunks the save has, from region headers like
    /// [`Self::chunk_rings`] (chunks that aren't fully generated count too).
    pub fn saved_chunks(&self, dim: Dimension, set: &ChunkSet) -> Result<u64, WorldError> {
        let dir = self
            .region_dir(dim)
            .ok_or(WorldError::NoDimension(dim.id()))?;
        rings::saved_in(&dir, set)
    }

    /// Reads region `region` of `dim` as one map tile at far-terrain `level` (0–4; M18 task
    /// 1): the top column of every `2ⁿ × 2ⁿ` blocks of its saved, fully generated chunks,
    /// interning blocks into `states` and biomes into `biomes`.
    pub fn load_map_region(
        &self,
        dim: Dimension,
        region: (i32, i32),
        level: u8,
        states: &mut BlockStates,
        biomes: &mut Biomes,
    ) -> Result<map::MapRegion, WorldError> {
        let dir = self
            .region_dir(dim)
            .ok_or(WorldError::NoDimension(dim.id()))?;
        map::load_region(&dir, region, level, states, biomes)
    }

    /// Region files of `dim` (`r.<x>.<z>.mca`), sorted; none when the dimension has no
    /// region folder.
    pub fn map_regions(&self, dim: Dimension) -> Result<Vec<(i32, i32)>, WorldError> {
        match self.region_dir(dim) {
            Some(dir) => map::list_regions(&dir),
            None => Ok(Vec::new()),
        }
    }

    /// Reads every block in `selection` of `dim` into a [`BlockGrid`].
    ///
    /// Only fully generated chunks (`Status` = `minecraft:full`) are loaded; missing, partial
    /// and unreadable chunks are counted in [`LoadStats`] and left as air. `progress(done,
    /// total)` is called after each chunk.
    pub fn load(
        &self,
        dim: Dimension,
        selection: &Selection,
        progress: impl FnMut(usize, usize),
    ) -> Result<(BlockGrid, LoadStats), WorldError> {
        let dir = self
            .region_dir(dim)
            .ok_or(WorldError::NoDimension(dim.id()))?;
        load::load(&dir, selection, None, progress)
    }

    /// [`Self::load`] reading only the chunks of `selection` that are in `only` (a free-shape
    /// selection, M18 task 2; pass its bounding box, [`ChunkSet::selection`]). The other
    /// chunks stay air and take no memory.
    pub fn load_only(
        &self,
        dim: Dimension,
        selection: &Selection,
        only: &ChunkSet,
        progress: impl FnMut(usize, usize),
    ) -> Result<(BlockGrid, LoadStats), WorldError> {
        let dir = self
            .region_dir(dim)
            .ok_or(WorldError::NoDimension(dim.id()))?;
        load::load(&dir, selection, Some(only), progress)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::IVec3;

    #[test]
    fn selection_around_spawn_covers_whole_chunks() {
        let s = Selection::around(IVec3::new(-480, 66, 320), 1, -64, 319);
        assert_eq!(s.min, IVec3::new(-496, -64, 304));
        assert_eq!(s.max, IVec3::new(-449, 319, 351));
        assert_eq!(s.size(), IVec3::new(48, 384, 48));
        let chunks: Vec<_> = s.chunks().collect();
        assert_eq!(chunks.len(), 9);
        assert_eq!(chunks[0], (-31, 19));
        assert_eq!(chunks[8], (-29, 21));
        assert!(s.contains(IVec3::new(-449, 319, 304)));
        assert!(!s.contains(IVec3::new(-448, 0, 320)));
    }

    #[test]
    fn selection_new_orders_corners() {
        let s = Selection::new(IVec3::new(5, 0, -3), IVec3::new(-2, 10, 4));
        assert_eq!(s.min, IVec3::new(-2, 0, -3));
        assert_eq!(s.max, IVec3::new(5, 10, 4));
        // Partial chunks still list the chunks they touch: x and z both span chunks -1 and 0.
        assert_eq!(
            s.chunks().collect::<Vec<_>>(),
            [(-1, -1), (0, -1), (-1, 0), (0, 0)]
        );
    }

    #[test]
    fn block_state_display() {
        let s = BlockState::new("minecraft:oak_stairs")
            .with("half", "bottom")
            .with("facing", "north");
        assert_eq!(
            s.to_string(),
            "minecraft:oak_stairs[facing=north,half=bottom]"
        );
        assert_eq!(
            BlockState::new("minecraft:air").to_string(),
            "minecraft:air"
        );
    }
}
