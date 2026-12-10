//! The world's pack vertices in pooled pages (M22, section-level engine geometry): per pass
//! a list of vertex buffers ("pages"), each chunk column's quads one range in one page, so
//! a live reload rewrites only the chunks the game saved
//! ([`ShaderPackRenderer::update_world`]). Draws follow the chunks in mesh order across the
//! pages, joining chunks that sit next to each other in a page: one per page after a fresh
//! upload, and the blending order of the translucent pass stays the mesh order after
//! updates.

use std::collections::BTreeMap;

use aktis_render::GpuContext;
use aktis_render::pool::RangeAlloc;
use glam::{IVec2, IVec3};

use super::{GpuGroups, GpuWorld, ShaderPackRenderer, WorldBatch};
use crate::atlas::Atlas;
use crate::geometry::{DrawGroup, PackSection, PackVertex};

/// Smallest page added when a chunk fits in no page (quads).
const MIN_PAGE_QUADS: u64 = 4096;

/// Where a chunk column's quads of one pass are: page and range (quads).
#[derive(Debug, Clone, Copy)]
struct Slot {
    page: usize,
    first: u64,
    quads: u64,
}

/// One chunk column's pack geometry.
#[derive(Debug, Default)]
struct PackChunk {
    slots: [Option<Slot>; 3],
    /// Its entity and block-entity quads by (group, id), sections in mesh order (they are
    /// uploaded together after every change).
    groups: BTreeMap<(DrawGroup, i32), Vec<PackVertex>>,
}

/// The pools' bookkeeping: free ranges per page and every chunk's ranges.
#[derive(Debug, Default)]
pub(super) struct WorldPool {
    /// Per pass, per page (parallel to [`GpuWorld::passes`]).
    allocs: [Vec<RangeAlloc>; 3],
    /// By (z, x), the mesh's order.
    chunks: BTreeMap<(i32, i32), PackChunk>,
}

impl WorldPool {
    /// Rebuilds the world's draws from the chunks in mesh order, joining chunks that sit
    /// next to each other in a page; returns the largest draw (quads).
    fn runs(&self, world: &mut GpuWorld) -> u32 {
        let mut largest = 0;
        for pass in 0..3 {
            let draws = &mut world.draws[pass];
            draws.clear();
            for chunk in self.chunks.values() {
                let Some(s) = chunk.slots[pass] else {
                    continue;
                };
                match draws.last_mut() {
                    Some((page, first, quads))
                        if *page == s.page && u64::from(*first + *quads) == s.first =>
                    {
                        *quads += s.quads as u32;
                    }
                    _ => draws.push((s.page, s.first as u32, s.quads as u32)),
                }
            }
            largest = draws.iter().map(|d| d.2).fold(largest, u32::max);
        }
        largest
    }

    /// The entity and block-entity quads of every chunk, in mesh order.
    fn groups(&self) -> BTreeMap<(DrawGroup, i32), Vec<PackVertex>> {
        let mut all: BTreeMap<(DrawGroup, i32), Vec<PackVertex>> = BTreeMap::new();
        for chunk in self.chunks.values() {
            for (key, v) in &chunk.groups {
                all.entry(*key).or_default().extend_from_slice(v);
            }
        }
        all
    }
}

/// A chunk in a staging list: (chunk, first quad in staging, quads).
type StagedChunk = ((i32, i32), u64, u64);

/// A world upload in progress ([`ShaderPackRenderer::begin_world`]): sections, pushed in
/// mesh order, are copied into one staging list per pass, and a list goes to a new page
/// whenever it holds a batch (32 MiB) or more, without splitting a chunk. At most about one
/// batch per pass is held on the CPU.
#[derive(Debug)]
pub struct WorldUpload {
    pub(super) world: GpuWorld,
    pool: WorldPool,
    /// Vertices not uploaded yet: solid, cutout, translucent.
    staging: [Vec<PackVertex>; 3],
    /// Chunks in `staging` per pass: (chunk, first quad in staging, quads).
    staged: [Vec<StagedChunk>; 3],
    /// The chunk being pushed and where it starts in each staging list (quads).
    current: Option<(IVec2, [u64; 3])>,
    /// Quads per page (a batch).
    batch_quads: u64,
    /// Vertex bytes uploaded so far.
    uploaded: u64,
}

impl WorldUpload {
    /// A streamed upload with positions relative to `origin` and pages of `batch_quads`.
    pub(super) fn new(origin: IVec3, batch_quads: u64) -> Self {
        Self {
            world: GpuWorld {
                origin,
                ..Default::default()
            },
            pool: WorldPool::default(),
            staging: Default::default(),
            staged: Default::default(),
            current: None,
            batch_quads: batch_quads.max(1),
            uploaded: 0,
        }
    }

    /// Uses pages of `quads` quads instead of the default 32 MiB batches (tests and
    /// tuning). A chunk is never split, so a chunk larger than that gets a page of its own.
    pub fn with_batch_quads(mut self, quads: usize) -> Self {
        self.batch_quads = (quads as u64).max(1);
        self
    }

    /// Adds a section's vertices (sections in mesh order: a chunk column's in one run),
    /// uploading every page that fills up.
    pub fn push(&mut self, gpu: &GpuContext, section: &PackSection) {
        let c = IVec2::new(section.key.x, section.key.z);
        if self.current.map(|(cur, _)| cur) != Some(c) {
            self.close_chunk(gpu);
            self.current = Some((c, self.staging.each_ref().map(|s| (s.len() / 4) as u64)));
            self.pool.chunks.entry((c.y, c.x)).or_default();
        }
        let chunk = self.pool.chunks.get_mut(&(c.y, c.x)).expect("added above");
        for (key, vertices) in &section.groups {
            chunk
                .groups
                .entry(*key)
                .or_default()
                .extend_from_slice(vertices);
        }
        for (pass, vertices) in [&section.solid, &section.cutout, &section.translucent]
            .into_iter()
            .enumerate()
        {
            let staged = (self.staging[pass].len() / 4) as u64;
            let start = self.current.expect("set above").1[pass];
            if staged > start && staged + (vertices.len() / 4) as u64 > self.batch_quads {
                // Upload the chunks before this one; this chunk starts the next page.
                self.flush(gpu, pass, start);
                if let Some((_, s)) = &mut self.current {
                    s[pass] = 0;
                }
            }
            self.staging[pass].extend_from_slice(vertices);
        }
    }

    /// Records the chunk being pushed in the staging lists it has quads in, uploading
    /// lists that hold a page.
    fn close_chunk(&mut self, gpu: &GpuContext) {
        let Some((c, start)) = self.current.take() else {
            return;
        };
        for pass in 0..3 {
            let end = (self.staging[pass].len() / 4) as u64;
            if end > start[pass] {
                self.staged[pass].push(((c.y, c.x), start[pass], end - start[pass]));
            }
            if end >= self.batch_quads {
                self.flush(gpu, pass, end);
            }
        }
    }

    /// Uploads the first `quads` staged quads of `pass` as a new page (with 1/16 room for
    /// reloads) and gives the chunks in them their slots.
    fn flush(&mut self, gpu: &GpuContext, pass: usize, quads: u64) {
        if quads == 0 {
            return;
        }
        let page = self.world.passes[pass].len();
        let capacity = quads + quads / 16;
        let buffer = new_page(gpu, capacity);
        let vertices = &self.staging[pass][..quads as usize * 4];
        gpu.queue
            .write_buffer(&buffer, 0, bytemuck::cast_slice(vertices));
        self.uploaded += quads * 4 * PackVertex::SIZE;
        self.world.passes[pass].push(WorldBatch { buffer });
        let mut alloc = RangeAlloc::new(capacity);
        let mut rest = Vec::new();
        for (c, first, n) in self.staged[pass].drain(..) {
            if first < quads {
                let at = alloc.alloc(n).expect("sized for its chunks");
                debug_assert_eq!(at, first);
                self.pool.chunks.get_mut(&c).expect("pushed").slots[pass] = Some(Slot {
                    page,
                    first: at,
                    quads: n,
                });
            } else {
                rest.push((c, first - quads, n));
            }
        }
        self.staged[pass] = rest;
        self.pool.allocs[pass].push(alloc);
        self.staging[pass].drain(..quads as usize * 4);
        // Keep staging memory bounded on big worlds.
        gpu.queue.submit([]);
    }

    /// Vertex bytes uploaded so far.
    pub fn uploaded_bytes(&self) -> u64 {
        self.uploaded
    }
}

/// An empty page of `quads` quads.
fn new_page(gpu: &GpuContext, quads: u64) -> wgpu::Buffer {
    gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("shader-pack vertices"),
        size: quads * 4 * PackVertex::SIZE,
        // Storage too: vertex replays read the pages (M24 task 3).
        usage: wgpu::BufferUsages::VERTEX
            | wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl ShaderPackRenderer {
    /// Ends a streamed upload: the last pages, the index buffer, the entity quads and the
    /// atlas. Replaces the world drawn so far.
    pub fn finish_world(&mut self, gpu: &GpuContext, mut upload: WorldUpload, atlas: &Atlas) {
        upload.close_chunk(gpu);
        for pass in 0..3 {
            let quads = (upload.staging[pass].len() / 4) as u64;
            upload.flush(gpu, pass, quads);
        }
        let mut world = upload.world;
        let pool = upload.pool;
        let largest = pool.runs(&mut world);
        world.set_index(gpu, largest);
        self.groups = GpuGroups::upload(gpu, world.origin, &pool.groups());
        self.world = world;
        self.pool = pool;
        self.props = GpuGroups::default();
        self.atlas_layout = Some(atlas.layout());
        self.atlas_animator =
            aktis_render::textures::TextureAnimator::new(atlas.animations().clone());
        self.resources.set_atlas(atlas.upload(gpu), atlas.size());
    }

    /// Uploads `atlas` in place of the world's, keeping its geometry: it must lay every
    /// tile out where the old one did ([`Atlas::grown`], M22 task 2).
    pub fn set_atlas(&mut self, gpu: &GpuContext, atlas: &Atlas) {
        self.atlas_layout = Some(atlas.layout());
        self.atlas_animator =
            aktis_render::textures::TextureAnimator::new(atlas.animations().clone());
        self.resources.set_atlas(atlas.upload(gpu), atlas.size());
    }

    /// Replaces the geometry of the given chunk columns with their sections (a live
    /// reload, M22 task 5): `chunks` lists each changed chunk with its pack sections in mesh
    /// order (none for a chunk that is now empty). Only their ranges are rewritten; a chunk
    /// that fits in no page gets a new one. The entity quads are uploaded again. Without an
    /// uploaded world nothing happens.
    pub fn update_world(&mut self, gpu: &GpuContext, chunks: Vec<(IVec2, Vec<PackSection>)>) {
        if self.world.index.is_none() && self.pool.chunks.is_empty() {
            return;
        }
        let max_page = (super::MAX_BATCH_BYTES.min(gpu.device.limits().max_buffer_size)
            / (4 * PackVertex::SIZE))
            .max(1);
        for (c, _) in &chunks {
            if let Some(old) = self.pool.chunks.remove(&(c.y, c.x)) {
                for (pass, slot) in old.slots.iter().enumerate() {
                    if let Some(s) = slot {
                        self.pool.allocs[pass][s.page].free(s.first, s.quads);
                    }
                }
            }
        }
        for (c, sections) in chunks {
            if sections.is_empty() {
                continue;
            }
            let mut chunk = PackChunk::default();
            for s in &sections {
                for (key, v) in &s.groups {
                    chunk.groups.entry(*key).or_default().extend_from_slice(v);
                }
            }
            for pass in 0..3 {
                fn list(s: &PackSection, pass: usize) -> &[PackVertex] {
                    match pass {
                        0 => &s.solid,
                        1 => &s.cutout,
                        _ => &s.translucent,
                    }
                }
                let vertices: Vec<PackVertex> = sections
                    .iter()
                    .flat_map(|s| list(s, pass).iter().copied())
                    .collect();
                let quads = (vertices.len() / 4) as u64;
                if quads == 0 {
                    continue;
                }
                let allocs = &mut self.pool.allocs[pass];
                let found = allocs
                    .iter_mut()
                    .enumerate()
                    .find_map(|(page, a)| a.alloc(quads).map(|first| (page, first)));
                let (page, first) = found.unwrap_or_else(|| {
                    let total: u64 = allocs.iter().map(RangeAlloc::capacity).sum();
                    let size = (total / 16).max(MIN_PAGE_QUADS).min(max_page).max(quads);
                    self.world.passes[pass].push(WorldBatch {
                        buffer: new_page(gpu, size),
                    });
                    let mut a = RangeAlloc::new(size);
                    let first = a.alloc(quads).expect("fits");
                    allocs.push(a);
                    (allocs.len() - 1, first)
                });
                gpu.queue.write_buffer(
                    &self.world.passes[pass][page].buffer,
                    first * 4 * PackVertex::SIZE,
                    bytemuck::cast_slice(&vertices),
                );
                chunk.slots[pass] = Some(Slot { page, first, quads });
            }
            self.pool.chunks.insert((c.y, c.x), chunk);
        }
        let largest = self.pool.runs(&mut self.world);
        self.world.set_index(gpu, largest);
        self.groups = GpuGroups::upload(gpu, self.world.origin, &self.pool.groups());
    }
}
