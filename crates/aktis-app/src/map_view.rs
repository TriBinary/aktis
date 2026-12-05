//! The chunk map (M18 task 1): a top-down map of the chosen save, drawn in place of the
//! viewport (Viewport | Map).
//!
//! A worker thread reads region files as map tiles (`World::load_map_region`, at the
//! far-terrain level that matches the zoom) and paints them (`aktis_render::map`); the UI
//! keeps them as textures, least recently drawn dropped first past [`TILE_BUDGET`]. The map
//! pans with a drag and zooms with the scroll wheel around the pointer, from
//! [`MIN_ZOOM`] to [`MAX_ZOOM`] blocks per point. Icons: spawn, the save's players and the
//! camera with its heading; the area to load (detail and far squares) is outlined.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};

use aktis_assets::{AssetStack, BiomeColors};
use aktis_render::map::{MapLayer, map_palette, paint_tile};
use aktis_world::map::MapRegion;
use aktis_world::{BiomeId, Biomes, BlockStates, Dimension, World};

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
}

/// The load area outlined on the map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AreaOutline {
    /// Centre block (x, z); `None` = spawn.
    pub center: Option<(i32, i32)>,
    /// Detail radius in chunks.
    pub radius: i32,
    /// Far radius in chunks (0 = none).
    pub far_radius: i32,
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
        Err(e) => return send(Message::Failed(format!("Can't open the save: {e}"))),
    };
    let regions = match world.map_regions(Dimension::Overworld) {
        Ok(r) => r,
        Err(e) => return send(Message::Failed(format!("Can't list regions: {e}"))),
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
    let (stack, _) = match AssetStack::open(&source.jar, &source.packs) {
        Ok(s) => s,
        Err(e) => return send(Message::Failed(format!("Can't open the client jar: {e}"))),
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

    /// Draws the map over the whole of `ui`'s space. `camera` is the shown camera's position
    /// and forward direction.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        source: Option<MapSource>,
        area: AreaOutline,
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
                "Choose an instance and a save",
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
        let area_center = area.center.or(self.spawn);
        if self.center.is_none()
            && let Some((x, z)) = area_center
        {
            self.center = Some((f64::from(x) + 0.5, f64::from(z) + 0.5));
        }
        let Some(mut center) = self.center else {
            return;
        };

        // Pan and zoom.
        if response.dragged_by(egui::PointerButton::Primary) {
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

        // The area to load: detail square, far square.
        if let Some((cx, cz)) = area_center {
            let (ccx, ccz) = (cx.div_euclid(16), cz.div_euclid(16));
            let square = |r: i32| {
                let (x0, z0) = (f64::from((ccx - r) * 16), f64::from((ccz - r) * 16));
                let (x1, z1) = (f64::from((ccx + r + 1) * 16), f64::from((ccz + r + 1) * 16));
                egui::Rect::from_min_max(to_screen(x0, z0), to_screen(x1, z1))
            };
            if area.far_radius > area.radius {
                painter.rect_stroke(
                    square(area.far_radius),
                    0.0,
                    egui::Stroke::new(1.0, theme::DIM),
                    egui::StrokeKind::Middle,
                );
            }
            painter.rect_stroke(
                square(area.radius),
                0.0,
                egui::Stroke::new(1.5, theme::INK),
                egui::StrokeKind::Middle,
            );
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
