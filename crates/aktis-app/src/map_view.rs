//! The chunk map (M18 task 1): a top-down map of the chosen save, drawn in place of the
//! viewport (Viewport | Map).
//!
//! A worker thread reads region files as map tiles (`World::load_map_region`, at the
//! far-terrain level that matches the zoom) and paints them (`aktis_render::map`); the UI
//! keeps them as textures, least recently drawn dropped first past [`TILE_BUDGET`]. The map
//! pans with a drag and zooms with the scroll wheel around the pointer, from
//! [`MIN_ZOOM`] to [`MAX_ZOOM`] blocks per point. Icons: spawn, the save's players and the
//! camera with its heading; the area to load (detail and far squares) is outlined.
//!
//! Selecting (M18 task 2): with the Radius tool a click sets the Project panel's centre;
//! with a chunk set (the Chunks tool) a drag adds chunks, a right or Shift drag removes
//! them, and a middle drag pans. The set is outlined chunk by chunk with the far square
//! around its bounding box's centre.

use crate::strings::{fill, tr};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};

use aktis_assets::{AssetStack, BiomeColors};
use aktis_render::map::{MapLayer, map_palette, paint_tile};
use aktis_world::map::MapRegion;
use aktis_world::{BiomeId, Biomes, BlockStates, ChunkSet, Dimension, World};

use crate::project::SelectionSettings;
use crate::theme;

/// Fewest blocks per point (most zoomed in: 8 points a block).
pub const MIN_ZOOM: f32 = 1.0 / 8.0;
/// Most blocks per point (16 blocks a point).
pub const MAX_ZOOM: f32 = 16.0;
/// Bytes of tile pictures kept (RGBA plus biome ids).
pub const TILE_BUDGET: usize = 384 << 20;
/// Blocks per region side.
const REGION_BLOCKS: f64 = 512.0;

/// What the map reads: a save, with the jar and packs its colours come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapSource {
    /// Save folder.
    pub world: PathBuf,
    /// Client jar.
    pub jar: PathBuf,
    /// Resource packs, lowest priority first.
    pub packs: Vec<PathBuf>,
    /// The instance's mod jars, lowest priority first (M18 task 6).
    pub mods: Vec<PathBuf>,
}

/// Chunks `(x, z)` on the line from chunk `a` to chunk `b`, both included, with no
/// diagonal gaps (a fast drag paints every chunk it crosses).
pub fn chunk_line(a: (i32, i32), b: (i32, i32)) -> Vec<(i32, i32)> {
    let (dx, dz) = (b.0 - a.0, b.1 - a.1);
    let steps = dx.abs() + dz.abs();
    if steps == 0 {
        return vec![a];
    }
    // Walk one axis step at a time towards b, choosing the axis that stays nearest the line.
    let mut out = Vec::with_capacity(steps as usize + 1);
    let (mut x, mut z) = a;
    out.push((x, z));
    let (sx, sz) = (dx.signum(), dz.signum());
    let (ax, az) = (i64::from(dx.abs()), i64::from(dz.abs()));
    let (mut ix, mut iz) = (0i64, 0i64);
    while ix < ax || iz < az {
        // Compare (ix + 0.5) / ax with (iz + 0.5) / az.
        if iz >= az || (ix < ax && (2 * ix + 1) * az < (2 * iz + 1) * ax) {
            x += sx;
            ix += 1;
        } else {
            z += sz;
            iz += 1;
        }
        out.push((x, z));
    }
    out
}

/// Adds (`add`) or removes the chunks from `a` to `b` in `set`; the last chunk is never
/// removed (an empty set would stop being one). True if the set changed.
pub fn paint(set: &mut ChunkSet, a: (i32, i32), b: (i32, i32), add: bool) -> bool {
    let mut changed = false;
    for c in chunk_line(a, b) {
        changed |= if add {
            set.insert(c)
        } else {
            set.len() > 1 && set.remove(c)
        };
    }
    changed
}

/// A drag that paints chunks: whether it adds, and the chunk it was last over.
#[derive(Debug, Clone, Copy)]
struct Stroke {
    add: bool,
    last: (i32, i32),
}

/// A tile to read: region x, z, level and layer.
type TileKey = (i32, i32, u8, MapLayer);

/// The far-terrain level for `blocks_per_pixel`: one column per pixel or finer.
pub fn level_for(blocks_per_pixel: f32) -> u8 {
    if blocks_per_pixel < 2.0 {
        0
    } else {
        (blocks_per_pixel.log2().floor() as u8).min(aktis_world::lod::MAX_LEVEL)
    }
}

/// From the worker.
enum Message {
    /// The save's region files, spawn and players (position, yaw).
    Opened {
        regions: Vec<(i32, i32)>,
        spawn: (i32, i32),
        players: Vec<([f64; 3], f32)>,
    },
    /// A painted tile and its biome names so far.
    Tile {
        key: TileKey,
        side: usize,
        rgba: Vec<u8>,
        biomes: Vec<BiomeId>,
        names: Arc<Vec<String>>,
    },
    /// The save or jar can't be opened.
    Failed(String),
}

/// Tiles the UI wants, nearest first (those in view it doesn't hold), tiles it dropped,
/// and whether the worker should stop.
#[derive(Default)]
struct Wanted {
    tiles: Vec<TileKey>,
    forget: Vec<TileKey>,
    quit: bool,
}

/// The worker thread and its channels.
struct Worker {
    source: MapSource,
    wanted: Arc<(Mutex<Wanted>, Condvar)>,
    rx: Receiver<Message>,
}

impl Worker {
    fn start(source: MapSource, ctx: egui::Context) -> Self {
        let wanted = Arc::new((Mutex::new(Wanted::default()), Condvar::new()));
        let (tx, rx) = channel();
        let thread_source = source.clone();
        let thread_wanted = wanted.clone();
        let spawned = std::thread::Builder::new()
            .name("aktis map".into())
            .spawn(move || run(thread_source, thread_wanted, tx, ctx));
        if let Err(e) = spawned {
            log::error!("map worker: {e}");
        }
        Self { source, wanted, rx }
    }

    /// Replaces the wanted list (nearest first) and passes on dropped tiles, which the
    /// worker reads again when they are wanted again.
    fn want(&mut self, tiles: Vec<TileKey>, forget: Vec<TileKey>) {
        let (lock, cv) = &*self.wanted;
        let mut w = lock.lock().expect("map queue");
        if w.tiles != tiles || !forget.is_empty() {
            w.tiles = tiles;
            w.forget.extend(forget);
            cv.notify_one();
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let (lock, cv) = &*self.wanted;
        if let Ok(mut w) = lock.lock() {
            w.quit = true;
            cv.notify_one();
        }
    }
}

/// The worker: opens the save and the assets, then reads and paints wanted tiles until told
/// to stop. Block states and biomes are interned into one table for the whole map; the
/// palette is rebuilt when it grows.
fn run(
    source: MapSource,
    wanted: Arc<(Mutex<Wanted>, Condvar)>,
    tx: Sender<Message>,
    ctx: egui::Context,
) {
    let send = |m: Message| {
        let _ = tx.send(m);
        ctx.request_repaint();
    };
    let world = match World::open(&source.world) {
        Ok(w) => w,
        Err(e) => {
            return send(Message::Failed(fill(
                tr().can_t_open_the_save,
                &[("e", &e)],
            )));
        }
    };
    let regions = match world.map_regions(Dimension::Overworld) {
        Ok(r) => r,
        Err(e) => return send(Message::Failed(fill(tr().can_t_list_regions, &[("e", &e)]))),
    };
    let spawn = world.info().spawn.map_or((0, 0), |s| (s.x, s.z));
    let everywhere = aktis_world::Selection::new(
        glam::IVec3::new(-30_000_000, -2048, -30_000_000),
        glam::IVec3::new(30_000_000, 2048, 30_000_000),
    );
    let players = world
        .load_players(Dimension::Overworld, &everywhere)
        .iter()
        .map(|p| (p.pos.to_array(), p.rotation[0]))
        .collect();
    send(Message::Opened {
        regions,
        spawn,
        players,
    });
    let (stack, _) = match AssetStack::open_with_mods(&source.jar, &source.mods, &source.packs) {
        Ok(s) => s,
        Err(e) => {
            return send(Message::Failed(fill(
                tr().can_t_open_the_client_jar,
                &[("e", &e)],
            )));
        }
    };
    let colors = BiomeColors::load(&stack, &BiomeColors::datapacks(&source.world));
    let mut states = BlockStates::default();
    let mut biomes = Biomes::default();
    let mut palette = None;
    let mut names = Arc::new(Vec::new());
    // Tiles sent; the UI keeps them until it says it dropped them.
    let mut served: HashSet<TileKey> = HashSet::new();
    loop {
        let key = {
            let (lock, cv) = &*wanted;
            let mut w = lock.lock().expect("map queue");
            loop {
                if w.quit {
                    return;
                }
                for k in std::mem::take(&mut w.forget) {
                    served.remove(&k);
                }
                if let Some(k) = w.tiles.iter().find(|k| !served.contains(k)) {
                    break *k;
                }
                w = cv.wait(w).expect("map queue");
            }
        };
        served.insert(key);
        let (rx, rz, level, layer) = key;
        let t = std::time::Instant::now();
        let tile = match world.load_map_region(
            Dimension::Overworld,
            (rx, rz),
            level,
            &mut states,
            &mut biomes,
        ) {
            Ok(t) => t,
            Err(e) => {
                log::warn!("map region {rx},{rz}: {e}");
                MapRegion::empty((rx, rz), level)
            }
        };
        if names.len() != biomes.len() {
            names = Arc::new(biomes.iter().map(|(_, n)| n.to_owned()).collect());
        }
        let stale = palette
            .as_ref()
            .is_none_or(|(s, b, _)| *s != states.len() || *b != biomes.len());
        if layer == MapLayer::Surface && stale {
            let p = map_palette(&stack, &states, &biomes, &colors);
            palette = Some((states.len(), biomes.len(), p));
        }
        let rgba = match &palette {
            Some((_, _, p)) => paint_tile(&tile, p, &biomes, layer),
            None => paint_tile(
                &tile,
                &aktis_render::lod::LodPalette::from_colors(Vec::new(), Vec::new()),
                &biomes,
                layer,
            ),
        };
        log::debug!(
            "map tile {rx},{rz} level {level}: {} chunks in {:.0} ms",
            tile.stats.loaded,
            t.elapsed().as_secs_f64() * 1e3
        );
        send(Message::Tile {
            key,
            side: tile.side(),
            rgba,
            biomes: tile.columns().iter().map(|c| c.biome).collect(),
            names: names.clone(),
        });
    }
}

/// A tile on the GPU, with its biomes for the hover line.
struct Tile {
    texture: egui::TextureHandle,
    side: usize,
    biomes: Vec<BiomeId>,
    /// Columns that have blocks.
    filled: Vec<bool>,
    names: Arc<Vec<String>>,
    last_drawn: u64,
}

impl Tile {
    fn bytes(&self) -> usize {
        self.side * self.side * 7
    }
}

/// The map's state.
pub struct MapView {
    worker: Option<Worker>,
    tiles: HashMap<TileKey, Tile>,
    regions: Option<HashSet<(i32, i32)>>,
    spawn: Option<(i32, i32)>,
    players: Vec<([f64; 3], f32)>,
    error: Option<String>,
    /// Block x, z at the middle of the map; `None` until placed on the area's centre.
    center: Option<(f64, f64)>,
    /// Blocks per point.
    zoom: f32,
    /// What the map shows.
    pub layer: MapLayer,
    frame: u64,
    /// The chunk-painting drag in progress.
    stroke: Option<Stroke>,
}

impl Default for MapView {
    fn default() -> Self {
        Self {
            worker: None,
            tiles: HashMap::new(),
            regions: None,
            spawn: None,
            players: Vec::new(),
            error: None,
            center: None,
            zoom: 1.0,
            layer: MapLayer::Surface,
            frame: 0,
            stroke: None,
        }
    }
}

impl MapView {
    /// Reads `source` (starting over when it changed; `None` stops reading).
    fn set_source(&mut self, source: Option<MapSource>, ctx: &egui::Context) {
        if self.worker.as_ref().map(|w| &w.source) == source.as_ref() {
            return;
        }
        let same_world =
            matches!((&self.worker, &source), (Some(w), Some(s)) if w.source.world == s.world);
        self.worker = source.map(|s| Worker::start(s, ctx.clone()));
        self.tiles.clear();
        self.error = None;
        if !same_world {
            self.regions = None;
            self.spawn = None;
            self.players.clear();
            self.center = None;
        }
    }

    fn receive(&mut self, ctx: &egui::Context) {
        let Some(worker) = &mut self.worker else {
            return;
        };
        while let Ok(m) = worker.rx.try_recv() {
            match m {
                Message::Opened {
                    regions,
                    spawn,
                    players,
                } => {
                    self.regions = Some(regions.into_iter().collect());
                    self.spawn = Some(spawn);
                    self.players = players;
                }
                Message::Tile {
                    key,
                    side,
                    rgba,
                    biomes,
                    names,
                } => {
                    let image = egui::ColorImage::from_rgba_unmultiplied([side, side], &rgba);
                    let options = egui::TextureOptions {
                        magnification: egui::TextureFilter::Nearest,
                        minification: egui::TextureFilter::Linear,
                        ..egui::TextureOptions::default()
                    };
                    let texture = ctx.load_texture(
                        format!("aktis map {} {} {}", key.0, key.1, key.2),
                        image,
                        options,
                    );
                    let filled = rgba.as_chunks::<4>().0.iter().map(|p| p[3] != 0).collect();
                    self.tiles.insert(
                        key,
                        Tile {
                            texture,
                            side,
                            biomes,
                            filled,
                            names,
                            last_drawn: self.frame,
                        },
                    );
                }
                Message::Failed(e) => self.error = Some(e),
            }
        }
    }

    /// Drops the least recently drawn tiles past the budget (never this frame's) and
    /// returns their keys.
    fn evict(&mut self) -> Vec<TileKey> {
        let mut dropped = Vec::new();
        let mut used: usize = self.tiles.values().map(Tile::bytes).sum();
        if used <= TILE_BUDGET {
            return dropped;
        }
        let mut by_age: Vec<(u64, TileKey)> =
            self.tiles.iter().map(|(k, t)| (t.last_drawn, *k)).collect();
        by_age.sort_unstable_by_key(|(age, _)| *age);
        for (age, key) in by_age {
            if used <= TILE_BUDGET || age == self.frame {
                break;
            }
            if let Some(t) = self.tiles.remove(&key) {
                used -= t.bytes();
                dropped.push(key);
            }
        }
        dropped
    }

    /// The save's spawn (block x, z), once read.
    pub fn spawn(&self) -> Option<(i32, i32)> {
        self.spawn
    }

    /// Draws the map over the whole of `ui`'s space and edits `sel` (the Project panel's
    /// selection) with the map tools. `camera` is the shown camera's position and forward
    /// direction.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        source: Option<MapSource>,
        sel: &mut SelectionSettings,
        camera: (glam::Vec3, glam::Vec3),
    ) {
        let ctx = ui.ctx().clone();
        self.set_source(source, &ctx);
        self.receive(&ctx);
        self.frame += 1;
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, theme::BG);
        if self.worker.is_none() {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                tr().choose_an_instance_and_a_save,
                egui::FontId::proportional(13.0),
                theme::DIM,
            );
            return;
        };
        if let Some(e) = &self.error {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                e,
                egui::FontId::proportional(13.0),
                theme::ERROR,
            );
            return;
        }
        let start = area_chunk(sel, self.spawn);
        if self.center.is_none()
            && let Some((cx, cz)) = start
        {
            self.center = Some((f64::from(cx * 16 + 8), f64::from(cz * 16 + 8)));
        }
        let Some(mut center) = self.center else {
            return;
        };

        // Pan (a primary drag with the Radius tool, a middle drag always) and zoom.
        let painting = sel.chunks.is_some();
        let pan = response.dragged_by(egui::PointerButton::Middle)
            || (!painting && response.dragged_by(egui::PointerButton::Primary));
        if pan {
            let d = response.drag_delta();
            center.0 -= f64::from(d.x * self.zoom);
            center.1 -= f64::from(d.y * self.zoom);
        }
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if response.hovered()
            && scroll != 0.0
            && let Some(pointer) = response.hover_pos()
        {
            let before = to_world(pointer, rect, center, self.zoom);
            self.zoom = (self.zoom * (-scroll * 0.004).exp()).clamp(MIN_ZOOM, MAX_ZOOM);
            let after = to_world(pointer, rect, center, self.zoom);
            center.0 += before.0 - after.0;
            center.1 += before.1 - after.1;
        }
        self.center = Some(center);
        let zoom = self.zoom;
        let to_screen = |x: f64, z: f64| {
            rect.center()
                + egui::vec2(
                    ((x - center.0) / f64::from(zoom)) as f32,
                    ((z - center.1) / f64::from(zoom)) as f32,
                )
        };

        // Tiles in view, nearest the middle first.
        let level = level_for(zoom / ctx.pixels_per_point());
        let (min, max) = (
            to_world(rect.min, rect, center, zoom),
            to_world(rect.max, rect, center, zoom),
        );
        let r0 = (
            (min.0 / REGION_BLOCKS).floor() as i32,
            (min.1 / REGION_BLOCKS).floor() as i32,
        );
        let r1 = (
            (max.0 / REGION_BLOCKS).floor() as i32,
            (max.1 / REGION_BLOCKS).floor() as i32,
        );
        let mut visible = Vec::new();
        if let Some(regions) = &self.regions {
            for rz in r0.1..=r1.1 {
                for rx in r0.0..=r1.0 {
                    if regions.contains(&(rx, rz)) {
                        visible.push((rx, rz));
                    }
                }
            }
        }
        let mid = (
            center.0 / REGION_BLOCKS - 0.5,
            center.1 / REGION_BLOCKS - 0.5,
        );
        visible.sort_by(|a, b| {
            let d = |r: &(i32, i32)| {
                (f64::from(r.0) - mid.0).powi(2) + (f64::from(r.1) - mid.1).powi(2)
            };
            d(a).total_cmp(&d(b))
        });
        let mut wanted = Vec::new();
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        for &(rx, rz) in &visible {
            let key = (rx, rz, level, self.layer);
            let shown = if self.tiles.contains_key(&key) {
                Some(key)
            } else {
                wanted.push(key);
                // Another level of the same tile while this one is read.
                (0..=aktis_world::lod::MAX_LEVEL)
                    .map(|l| (rx, rz, l, self.layer))
                    .find(|k| self.tiles.contains_key(k))
            };
            if let Some(k) = shown
                && let Some(tile) = self.tiles.get_mut(&k)
            {
                tile.last_drawn = self.frame;
                let (x0, z0) = (f64::from(rx) * REGION_BLOCKS, f64::from(rz) * REGION_BLOCKS);
                let r = egui::Rect::from_min_max(
                    to_screen(x0, z0),
                    to_screen(x0 + REGION_BLOCKS, z0 + REGION_BLOCKS),
                );
                painter.image(tile.texture.id(), r, uv, egui::Color32::WHITE);
            }
        }
        let dropped = self.evict();
        if let Some(worker) = &mut self.worker {
            worker.want(wanted, dropped);
        }

        // Tools: the Radius tool's click sets the centre; a chunk set is painted.
        let chunk_under = |p: egui::Pos2| {
            let (x, z) = to_world(p, rect, center, zoom);
            ((x / 16.0).floor() as i32, (z / 16.0).floor() as i32)
        };
        if let Some(set) = &mut sel.chunks {
            let (primary, secondary, shift) = ui.input(|i| {
                (
                    i.pointer.primary_down(),
                    i.pointer.secondary_down(),
                    i.modifiers.shift,
                )
            });
            let down = (primary || secondary)
                && (response.is_pointer_button_down_on() || self.stroke.is_some());
            match (
                down,
                response.interact_pointer_pos().or(response.hover_pos()),
            ) {
                (true, Some(p)) => {
                    let c = chunk_under(p);
                    let stroke = self.stroke.get_or_insert(Stroke {
                        add: primary && !shift,
                        last: c,
                    });
                    paint(set, stroke.last, c, stroke.add);
                    stroke.last = c;
                }
                _ => self.stroke = None,
            }
        } else {
            self.stroke = None;
            if response.clicked()
                && let Some(p) = response.interact_pointer_pos()
            {
                let (x, z) = to_world(p, rect, center, zoom);
                sel.center = Some((x.floor() as i32, z.floor() as i32));
            }
        }

        // The area to load: detail square or chunk set, far square.
        let chunk_rect = |x0: i32, z0: i32, x1: i32, z1: i32| {
            egui::Rect::from_min_max(
                to_screen(f64::from(x0 * 16), f64::from(z0 * 16)),
                to_screen(f64::from((x1 + 1) * 16), f64::from((z1 + 1) * 16)),
            )
        };
        if let Some((ccx, ccz)) = area_chunk(sel, self.spawn) {
            let square = |r: i32| chunk_rect(ccx - r, ccz - r, ccx + r, ccz + r);
            let far = sel.far_radius;
            if far > 0 && (sel.chunks.is_some() || far > sel.radius) {
                painter.rect_stroke(
                    square(far),
                    0.0,
                    egui::Stroke::new(1.0, theme::DIM),
                    egui::StrokeKind::Middle,
                );
            }
            match &sel.chunks {
                Some(set) => {
                    let fill = theme::INK.gamma_multiply(0.22);
                    for [z, x0, x1] in set.runs() {
                        let r = chunk_rect(x0, z, x1, z);
                        if r.intersects(rect) {
                            painter.rect_filled(r, 0.0, fill);
                        }
                    }
                    if let Some(((x0, z0), (x1, z1))) = set.bounds() {
                        painter.rect_stroke(
                            chunk_rect(x0, z0, x1, z1),
                            0.0,
                            egui::Stroke::new(1.0, theme::INK),
                            egui::StrokeKind::Middle,
                        );
                    }
                }
                None => {
                    painter.rect_stroke(
                        square(sel.radius),
                        0.0,
                        egui::Stroke::new(1.5, theme::INK),
                        egui::StrokeKind::Middle,
                    );
                }
            }
        }

        // Icons: spawn, players, camera.
        if let Some((x, z)) = self.spawn {
            let p = to_screen(f64::from(x) + 0.5, f64::from(z) + 0.5);
            let d = 5.0;
            painter.add(egui::Shape::convex_polygon(
                vec![
                    p + egui::vec2(0.0, -d),
                    p + egui::vec2(d, 0.0),
                    p + egui::vec2(0.0, d),
                    p + egui::vec2(-d, 0.0),
                ],
                theme::WARN,
                egui::Stroke::new(1.0, theme::BG),
            ));
        }
        for (pos, _) in &self.players {
            let p = to_screen(pos[0], pos[2]);
            painter.circle(p, 4.0, theme::INK, egui::Stroke::new(1.0, theme::BG));
        }
        let (pos, forward) = camera;
        let flat = glam::Vec2::new(forward.x, forward.z)
            .try_normalize()
            .unwrap_or(glam::Vec2::Y);
        let p = to_screen(f64::from(pos.x), f64::from(pos.z));
        let (f, s) = (egui::vec2(flat.x, flat.y), egui::vec2(-flat.y, flat.x));
        painter.add(egui::Shape::convex_polygon(
            vec![
                p + f * 9.0,
                p - f * 5.0 + s * 6.0,
                p - f * 2.0,
                p - f * 5.0 - s * 6.0,
            ],
            theme::ERROR,
            egui::Stroke::new(1.0, theme::BG),
        ));

        // Hover: block x, z and biome.
        if let Some(pointer) = response.hover_pos() {
            let (x, z) = to_world(pointer, rect, center, zoom);
            let (bx, bz) = (x.floor() as i64, z.floor() as i64);
            let mut text = format!("{bx}, {bz}");
            if let Some(name) = self.biome_at(bx, bz, level) {
                text.push_str(" · ");
                text.push_str(&biome_label(name));
            }
            painter.text(
                rect.left_bottom() + egui::vec2(8.0, -8.0),
                egui::Align2::LEFT_BOTTOM,
                text,
                egui::FontId::proportional(12.0),
                theme::INK,
            );
        }
    }

    /// The biome name at block `(x, z)` from a drawn tile (the wanted level first).
    fn biome_at(&self, x: i64, z: i64, level: u8) -> Option<&str> {
        let (rx, rz) = (x.div_euclid(512) as i32, z.div_euclid(512) as i32);
        let mut levels: Vec<u8> = (0..=aktis_world::lod::MAX_LEVEL).collect();
        levels.sort_by_key(|&l| l != level);
        let layers = [self.layer, MapLayer::Surface, MapLayer::Biomes];
        for l in levels {
            for layer in layers {
                let Some(tile) = self.tiles.get(&(rx, rz, l, layer)) else {
                    continue;
                };
                let step = 512 / tile.side as i64;
                let (tx, tz) = (x.rem_euclid(512) / step, z.rem_euclid(512) / step);
                let i = (tz * tile.side as i64 + tx) as usize;
                if !tile.filled.get(i).copied().unwrap_or(false) {
                    return None;
                }
                return tile
                    .biomes
                    .get(i)
                    .and_then(|&b| tile.names.get(usize::from(b)))
                    .map(String::as_str);
            }
        }
        None
    }
}

/// The detail area's centre chunk: the chunk set's bounding-box centre, else the chunk of
/// the centre or of `spawn`.
fn area_chunk(sel: &SelectionSettings, spawn: Option<(i32, i32)>) -> Option<(i32, i32)> {
    if let Some(c) = sel.chunks.as_ref().and_then(ChunkSet::center) {
        return Some(c);
    }
    let (x, z) = sel.center.or(spawn)?;
    Some((x.div_euclid(16), z.div_euclid(16)))
}

/// Block x, z under screen point `p`.
fn to_world(p: egui::Pos2, rect: egui::Rect, center: (f64, f64), zoom: f32) -> (f64, f64) {
    let d = p - rect.center();
    (
        center.0 + f64::from(d.x * zoom),
        center.1 + f64::from(d.y * zoom),
    )
}

/// `minecraft:dark_forest` → "Dark forest"; other namespaces keep theirs.
pub fn biome_label(name: &str) -> String {
    let (ns, path) = name.split_once(':').unwrap_or(("minecraft", name));
    let mut words = path.replace('_', " ");
    if let Some(first) = words.get(0..1) {
        words = first.to_uppercase() + &words[1..];
    }
    if ns == "minecraft" {
        words
    } else {
        format!("{words} ({ns})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_lines_have_no_gaps() {
        assert_eq!(chunk_line((2, 3), (2, 3)), [(2, 3)]);
        assert_eq!(chunk_line((0, 0), (3, 0)), [(0, 0), (1, 0), (2, 0), (3, 0)]);
        let diag = chunk_line((0, 0), (-2, 2));
        assert_eq!(diag.len(), 5);
        assert_eq!((diag[0], diag[4]), ((0, 0), (-2, 2)));
        for w in diag.windows(2) {
            let d = (w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs();
            assert_eq!(d, 1, "each step is to a side neighbour: {diag:?}");
        }
        // A long shallow line stays near the true line.
        let line = chunk_line((0, 0), (10, 2));
        assert_eq!(line.len(), 13);
        for &(x, z) in &line {
            assert!((f64::from(z) - f64::from(x) * 0.2).abs() <= 1.0, "{line:?}");
        }
    }

    #[test]
    fn painting_adds_and_removes_but_keeps_one_chunk() {
        let mut set = ChunkSet::square((0, 0), 0);
        assert!(paint(&mut set, (0, 0), (3, 0), true));
        assert_eq!(set.len(), 4);
        assert!(!paint(&mut set, (1, 0), (2, 0), true), "already there");
        assert!(paint(&mut set, (-5, 0), (5, 0), false));
        assert_eq!(set.len(), 1, "the last chunk stays");
    }

    #[test]
    fn the_area_centres_on_the_set_then_the_centre_then_spawn() {
        let mut sel = SelectionSettings::default();
        assert_eq!(area_chunk(&sel, None), None);
        assert_eq!(area_chunk(&sel, Some((-1, 40))), Some((-1, 2)));
        sel.center = Some((100, -100));
        assert_eq!(area_chunk(&sel, Some((-1, 40))), Some((6, -7)));
        sel.chunks = Some(ChunkSet::from_runs([[0, 10, 14]]));
        assert_eq!(area_chunk(&sel, Some((-1, 40))), Some((12, 0)));
    }

    #[test]
    fn zoom_picks_the_level() {
        assert_eq!(level_for(0.125), 0);
        assert_eq!(level_for(1.0), 0);
        assert_eq!(level_for(1.9), 0);
        assert_eq!(level_for(2.0), 1);
        assert_eq!(level_for(7.9), 2);
        assert_eq!(level_for(16.0), 4);
        assert_eq!(level_for(64.0), 4);
    }

    #[test]
    fn screen_and_world_agree() {
        let rect = egui::Rect::from_min_size(egui::pos2(100.0, 50.0), egui::vec2(400.0, 200.0));
        assert_eq!(
            to_world(rect.center(), rect, (10.0, -4.0), 2.0),
            (10.0, -4.0)
        );
        assert_eq!(to_world(rect.min, rect, (0.0, 0.0), 2.0), (-400.0, -200.0));
    }

    #[test]
    fn biome_labels_read_plainly() {
        assert_eq!(biome_label("minecraft:dark_forest"), "Dark forest");
        assert_eq!(biome_label("plains"), "Plains");
        assert_eq!(biome_label("terralith:glade"), "Glade (terralith)");
    }
}
