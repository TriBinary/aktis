//! Render dumps in the app (M15 task 6, ADR 0032): which project settings a dump must match
//! ([`dump_hash`]), where a job's dumps go ([`DumpPlan`]) and turning a dump into image
//! files ([`save_images`]). The file format is [`aktis_pt::dump`]. Behaviour:
//! `docs/subsystems/app.md` → "Render dumps".

use std::path::{Path, PathBuf};
use std::time::Duration;

use aktis_pt::denoise::{self, Stamp};
use aktis_pt::dump::{Dump, DumpError};
use aktis_pt::tiles::Assembly;
use aktis_render::export::{self, ImageFormat};
use aktis_render::tonemap::Look;

use crate::project_file::ProjectFile;

/// The folder in a project that holds its dumps.
pub const FOLDER: &str = "dumps";
/// Default of `[engine] dump_every`, minutes.
pub const DEFAULT_EVERY_MINUTES: u32 = 10;
/// Largest `[engine] dump_every`, minutes (a day).
pub const MAX_EVERY_MINUTES: u32 = 1440;

/// Where and when a path-traced job dumps its accumulation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DumpPlan {
    /// The folder of the frames' dumps (`<project>/dumps`): a frame's dump is
    /// `<frame file stem>.dump` there.
    pub dir: PathBuf,
    /// One file for every frame instead (the command line's `--dump`, stills).
    pub file: Option<PathBuf>,
    /// Dump the frame in progress this often (`None`: only on Stop and quit).
    pub every: Option<Duration>,
    /// Keep the dump of a finished frame (the command line's `--dump`); else it's deleted.
    pub keep: bool,
    /// [`dump_hash`] of the job's project.
    pub hash: u64,
    /// The project text, stored in each dump.
    pub project: String,
}

impl DumpPlan {
    /// The plan for a job in the project folder `root` from `project_text` (`p` parsed),
    /// at `size`, dumping every `minutes` (0 = only on Stop and quit).
    pub fn new(
        root: &Path,
        p: &ProjectFile,
        project_text: String,
        size: (u32, u32),
        minutes: u32,
    ) -> Self {
        Self {
            dir: root.join(FOLDER),
            file: None,
            every: (minutes > 0).then(|| Duration::from_secs(u64::from(minutes) * 60)),
            keep: false,
            hash: dump_hash(p, size),
            project: project_text,
        }
    }

    /// The dump of the frame written to `frame_file`.
    pub fn path(&self, frame_file: &Path) -> PathBuf {
        if let Some(file) = &self.file {
            return file.clone();
        }
        let stem = frame_file
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.dir
            .join(format!("{stem}.{}", aktis_pt::dump::EXTENSION))
    }

    /// The dump of tile `tile` of the frame written to `frame_file` (M15 task 9), or of the
    /// whole frame (`None`).
    pub fn tile_path(&self, frame_file: &Path, tile: Option<usize>) -> PathBuf {
        let path = self.path(frame_file);
        match tile {
            Some(i) => tile_file(&path, i),
            None => path,
        }
    }
}

/// The dump of tile `index` (from 0) next to a frame's dump `path`: `0004.dump` →
/// `0004.t01.dump`.
pub fn tile_file(path: &Path, index: usize) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!(
        "{stem}.t{:02}.{}",
        index + 1,
        aktis_pt::dump::EXTENSION
    ))
}

/// The tile dumps next to a frame's dump `path` that exist, in tile order.
pub fn tile_files(path: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(stem)) = (path.parent(), path.file_stem()) else {
        return Vec::new();
    };
    let prefix = format!("{}.t", stem.to_string_lossy());
    let suffix = format!(".{}", aktis_pt::dump::EXTENSION);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(u32, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let digits = name.strip_prefix(&prefix)?.strip_suffix(&suffix)?;
            let n = digits
                .chars()
                .all(|c| c.is_ascii_digit())
                .then(|| digits.parse().ok())??;
            Some((n, e.path()))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, p)| p).collect()
}

/// A file name without its folders (`/a/b/world` → `world`), so a project moved to another
/// machine hashes the same.
fn file_name(path: &mut Option<PathBuf>) {
    if let Some(p) = path {
        *p = p.file_name().map(PathBuf::from).unwrap_or_default();
    }
}

/// Hash of what changes a render's samples (ADR 0032): the scene without `[post]`, the
/// timeline, the path tracer's settings except spp, denoising, snapshots and dumps, the
/// world selection with its files by name (not folder), the packs by name, and the image
/// size. Dumps of the same hash can be continued and merged.
pub fn dump_hash(p: &ProjectFile, size: (u32, u32)) -> u64 {
    let mut p = p.clone();
    p.header = Default::default();
    p.scene.post = Default::default();
    p.engine.spp = 0;
    p.engine.denoise = false;
    p.engine.snapshot_every = 0;
    p.engine.dump_every = 0;
    p.engine.shader_pack = None;
    p.output = Default::default();
    p.views.clear();
    p.canvas = Default::default();
    p.world.watch = false;
    file_name(&mut p.world.game_folder);
    file_name(&mut p.world.jar);
    file_name(&mut p.world.save);
    file_name(&mut p.world.structure);
    for pack in &mut p.packs.enabled {
        *pack = pack.file_name().map(PathBuf::from).unwrap_or_default();
    }
    let mut bytes = p.to_toml().unwrap_or_default().into_bytes();
    bytes.extend_from_slice(&size.0.to_le_bytes());
    bytes.extend_from_slice(&size.1.to_le_bytes());
    aktis_pt::dump::fnv1a(&bytes)
}

/// The project a dump was made from.
pub fn project_of(dump: &Dump) -> Result<ProjectFile, String> {
    ProjectFile::from_job_toml(&dump.project).map_err(|e| format!("the dump's project: {e}"))
}

/// Saves the image of `dumps` (one dump, or one per tile of a tiled render: M15 task 9) as
/// `format` at `out` (tonemapped with its project's look for the display formats), and as
/// an EXR at `exr_copy` when given; denoised first (per tile) when `denoise` and this build
/// has OIDN (on this thread: seconds for a large image). Tiles missing from `dumps` stay
/// transparent.
pub fn save_images(
    dumps: &[Dump],
    out: &Path,
    format: ImageFormat,
    exr_copy: Option<&Path>,
    denoise: bool,
) -> Result<(), String> {
    let first = dumps.first().ok_or("no render dump")?;
    let project = project_of(first)?;
    let scene = project
        .timeline
        .scene_at(&project.scene, project.timeline.frame_time(first.frame));
    let look = Look::of(&scene);
    let denoise = denoise && denoise::AVAILABLE;
    let (image, noisy, passes) = match (dumps, first.accumulation.tile) {
        ([only], None) => {
            let input = only.accumulation.denoise_input(&look, Stamp::default());
            let raw = input.hdr(look.scale());
            let passes = input.pass_layers(look.scale());
            if denoise {
                let d = denoise::denoise(&input).map_err(|e| format!("denoising failed: {e}"))?;
                (d.hdr(look.scale(), &raw), Some(raw), passes)
            } else {
                (raw, None, passes)
            }
        }
        _ => {
            let image = image_size(dumps).map_err(|e| e.to_string())?;
            let mut assembly = Assembly::new(image);
            for dump in dumps {
                let placement = dump
                    .accumulation
                    .tile
                    .ok_or(DumpError::Mismatch("tile"))
                    .map_err(|e| e.to_string())?;
                let input = dump.accumulation.denoise_input(&look, Stamp::default());
                let raw = input.hdr(look.scale());
                let denoised = if denoise {
                    let d =
                        denoise::denoise(&input).map_err(|e| format!("denoising failed: {e}"))?;
                    Some(d.hdr(look.scale(), &raw))
                } else {
                    None
                };
                let passes = input.pass_layers(look.scale());
                assembly.paste(&placement.tile, &raw, denoised.as_ref(), &passes);
            }
            match assembly.denoised {
                Some(d) => (d, Some(assembly.raw), assembly.passes),
                None => (assembly.raw, None, assembly.passes),
            }
        }
    };
    let extra: Vec<export::ExrLayer<'_>> = noisy
        .as_ref()
        .map(|n| export::ExrLayer::rgba("noisy", n))
        .into_iter()
        .chain(aktis_pt::passes::exr_refs(&passes))
        .collect();
    let layers = if format == ImageFormat::Exr {
        &extra[..]
    } else {
        &[]
    };
    export::save_hdr(out, format, &image, Some(look.tonemapper), layers)
        .map_err(|e| format!("can't write {}: {e}", out.display()))?;
    if let Some(copy) = exr_copy {
        export::save_hdr(copy, ImageFormat::Exr, &image, None, &extra)
            .map_err(|e| format!("can't write {}: {e}", copy.display()))?;
    }
    Ok(())
}

/// The whole image's size of `dumps` (all tiles of one image, or one untiled dump).
pub fn image_size(dumps: &[Dump]) -> Result<(u32, u32), DumpError> {
    let first = dumps
        .first()
        .ok_or(DumpError::Corrupt("nothing to merge".into()))?;
    let size = first
        .accumulation
        .tile
        .map_or(first.accumulation.size, |t| t.image);
    for d in dumps {
        if d.accumulation.tile.map_or(d.accumulation.size, |t| t.image) != size {
            return Err(DumpError::Mismatch("size"));
        }
    }
    Ok(size)
}

/// Reads the dumps at `paths` and merges them ([`Dump::merge`]) per tile: one dump for an
/// untiled render, else one per tile, in tile order (rows from the top). Dumps of one image
/// in tiles and whole can't be mixed.
pub fn merge_files(paths: &[PathBuf]) -> Result<Vec<Dump>, String> {
    let dumps = paths
        .iter()
        .map(|p| Dump::read(p, true).map_err(|e| format!("{}: {e}", p.display())))
        .collect::<Result<Vec<_>, _>>()?;
    merge_tiles(dumps).map_err(|e| e.to_string())
}

/// [`merge_files`] on dumps already read.
pub fn merge_tiles(dumps: Vec<Dump>) -> Result<Vec<Dump>, DumpError> {
    let first = dumps
        .first()
        .ok_or(DumpError::Corrupt("nothing to merge".into()))?;
    let (hash, frame) = (first.hash, first.frame);
    if dumps.iter().any(|d| d.hash != hash) {
        return Err(DumpError::Mismatch("project settings"));
    }
    if dumps.iter().any(|d| d.frame != frame) {
        return Err(DumpError::Mismatch("frame"));
    }
    image_size(&dumps)?;
    let tiled = dumps
        .iter()
        .filter(|d| d.accumulation.tile.is_some())
        .count();
    if tiled != 0 && tiled != dumps.len() {
        return Err(DumpError::Mismatch("tile"));
    }
    let mut groups: Vec<(Option<aktis_pt::tiles::Tile>, Vec<Dump>)> = Vec::new();
    for d in dumps {
        let key = d.accumulation.tile.map(|t| t.tile);
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, g)) => g.push(d),
            None => groups.push((key, vec![d])),
        }
    }
    groups.sort_by_key(|(k, _)| k.map(|t| (t.core.y, t.core.x)));
    groups.into_iter().map(|(_, g)| Dump::merge(g)).collect()
}

/// What a finished Merge… made ([`merge_into`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Merged {
    /// Samples per pixel of the merged image ([`samples`]).
    pub spp: u32,
    /// Its size in pixels.
    pub size: (u32, u32),
    /// The tonemapper of the dumps' project.
    pub tonemapper: aktis_scene::Tonemapper,
}

/// Merge… (M15 task 6; on a worker since M21 task 11): reads and merges the dumps at `paths`
/// ([`merge_files`]) and saves the result as the render `file` of the project at `root`: its
/// PNG and EXR copy in `renders/`, denoised when the dumps' project denoises. Takes seconds
/// for a large image, so the app runs it off the UI thread ([`spawn_merge`]).
pub fn merge_into(paths: &[PathBuf], root: &Path, file: &str) -> Result<Merged, String> {
    use crate::render_history::{self, RenderHistory};
    let dumps = merge_files(paths)?;
    let project = project_of(&dumps[0])?;
    let dir = root.join(render_history::FOLDER);
    std::fs::create_dir_all(&dir).map_err(|e| format!("can't create {}: {e}", dir.display()))?;
    save_images(
        &dumps,
        &RenderHistory::path(root, file),
        ImageFormat::Png,
        Some(&render_history::float_copy(root, file)),
        project.engine.denoise,
    )?;
    Ok(Merged {
        spp: samples(&dumps),
        size: image_size(&dumps).unwrap_or_default(),
        tonemapper: project.scene.post.tonemapper,
    })
}

/// Runs [`merge_into`] on a new thread; its result arrives on the returned channel.
pub fn spawn_merge(
    paths: Vec<PathBuf>,
    root: PathBuf,
    file: String,
) -> std::sync::mpsc::Receiver<Result<Merged, String>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("aktis merge".into())
        .spawn(move || {
            let _ = tx.send(merge_into(&paths, &root, &file));
        })
        .expect("spawn the merge thread");
    rx
}

/// Samples per pixel of merged dumps: the fewest of any tile.
pub fn samples(dumps: &[Dump]) -> u32 {
    dumps.iter().map(Dump::samples).min().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hash_ignores_what_doesnt_change_samples() {
        let mut p = ProjectFile::default();
        p.world.save = Some(PathBuf::from("/home/a/saves/My World"));
        p.packs.enabled = vec![PathBuf::from("/home/a/packs/Faithful.zip")];
        let size = (640, 360);
        let h = dump_hash(&p, size);

        let mut same = p.clone();
        same.world.save = Some(PathBuf::from("D:/mc/saves/My World"));
        same.packs.enabled = vec![PathBuf::from("C:/packs/Faithful.zip")];
        same.engine.spp = 4096;
        same.engine.denoise = !p.engine.denoise;
        same.engine.dump_every = 3;
        same.scene.post.tonemapper = aktis_scene::Tonemapper::Agx;
        same.scene.post.light_groups.sun.strength = 2.0;
        assert_eq!(dump_hash(&same, size), h);

        let mut other = p.clone();
        other.engine.bounces += 1;
        assert_ne!(dump_hash(&other, size), h);
        let mut other = p.clone();
        other.scene.camera.yaw += 1.0;
        assert_ne!(dump_hash(&other, size), h);
        let mut other = p.clone();
        other.engine.lighting.passes = !p.engine.lighting.passes;
        assert_ne!(dump_hash(&other, size), h);
        let mut other = p.clone();
        other.world.save = Some(PathBuf::from("/home/a/saves/Other"));
        assert_ne!(dump_hash(&other, size), h);
        assert_ne!(dump_hash(&p, (640, 361)), h);
    }

    #[test]
    fn frames_dump_next_to_their_project() {
        let plan = DumpPlan::new(
            Path::new("/p"),
            &ProjectFile::default(),
            String::new(),
            (8, 8),
            10,
        );
        assert_eq!(plan.every, Some(Duration::from_secs(600)));
        assert_eq!(
            plan.path(Path::new("/p/renders/0004.png")),
            Path::new("/p/dumps/0004.dump")
        );
        assert_eq!(
            plan.path(Path::new("/out/frames/shot_0012.exr")),
            Path::new("/p/dumps/shot_0012.dump")
        );
        assert_eq!(
            plan.tile_path(Path::new("/p/renders/0004.png"), Some(2)),
            Path::new("/p/dumps/0004.t03.dump")
        );
        let once = DumpPlan {
            file: Some(PathBuf::from("/tmp/a.dump")),
            ..plan
        };
        assert_eq!(once.path(Path::new("x.png")), Path::new("/tmp/a.dump"));
        let off = DumpPlan::new(
            Path::new("/p"),
            &ProjectFile::default(),
            String::new(),
            (8, 8),
            0,
        );
        assert_eq!(off.every, None);
    }

    #[test]
    fn tiled_dumps_merge_per_tile_and_save_one_image() {
        use aktis_pt::dump::Accumulation;
        use aktis_pt::tiles::{Placement, Rect, Tile};
        let project = ProjectFile::default().to_toml().unwrap();
        // A 4×2 image in two 2×2 tiles (no margins); each pixel's value is its tile + 1.
        let dump = |tile: u32, samples: std::ops::Range<u32>| {
            let n = (samples.end - samples.start) as f32;
            let rect = Rect::new(2 * tile, 0, 2, 2);
            Dump {
                hash: 3,
                frame: 0,
                ranges: vec![samples.clone()],
                project: project.clone(),
                accumulation: Accumulation {
                    tile: Some(Placement {
                        tile: Tile {
                            core: rect,
                            render: rect,
                        },
                        image: (4, 2),
                    }),
                    size: (2, 2),
                    layers: 1,
                    samples: samples.end - samples.start,
                    accum: vec![[(tile + 1) as f32 * n, 0.0, 0.0, n]; 4],
                    features: [[0.5 * n, 0.5 * n, 0.5 * n, n], [0.0, 0.0, 1.0 * n, n]].repeat(4),
                },
            }
        };
        let merged = merge_tiles(vec![
            dump(1, 0..4),
            dump(0, 4..8),
            dump(0, 0..4),
            dump(1, 4..8),
        ])
        .unwrap();
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].accumulation.tile.unwrap().tile.core.x, 0);
        assert_eq!(merged[1].ranges, aktis_pt::dump::one_range(0, 8));
        assert_eq!(samples(&merged), 8);
        assert_eq!(image_size(&merged).unwrap(), (4, 2));

        let mut whole = dump(0, 8..12);
        whole.accumulation.tile = None;
        assert!(merge_tiles(vec![dump(0, 0..4), whole]).is_err());

        let dir = std::env::temp_dir().join(format!("aktis-tile-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("m.exr");
        save_images(&merged, &out, ImageFormat::Exr, None, false).unwrap();
        let image = export::read_exr(&out).unwrap();
        assert_eq!(image.size, (4, 2));
        let scale = Look::of(&ProjectFile::default().scene).scale();
        assert!(
            (image.rgba[0][0] - scale).abs() < 1e-5,
            "{:?}",
            image.rgba[0]
        );
        assert!(
            (image.rgba[3][0] - 2.0 * scale).abs() < 1e-5,
            "{:?}",
            image.rgba[3]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// M21 task 11: Merge… runs on a worker and saves the render's PNG and EXR copy.
    #[test]
    fn a_merge_runs_on_a_worker_and_saves_the_render() {
        use aktis_pt::dump::Accumulation;
        let mut p = ProjectFile::default();
        p.engine.denoise = false;
        p.scene.post.tonemapper = aktis_scene::Tonemapper::Agx;
        let project = p.to_toml().unwrap();
        let dump = |samples: std::ops::Range<u32>| {
            let n = (samples.end - samples.start) as f32;
            Dump {
                hash: 7,
                frame: 0,
                ranges: vec![samples.clone()],
                project: project.clone(),
                accumulation: Accumulation {
                    tile: None,
                    size: (3, 2),
                    layers: 1,
                    samples: samples.end - samples.start,
                    accum: vec![[0.5 * n, 0.5 * n, 0.5 * n, n]; 6],
                    features: [[0.5 * n, 0.5 * n, 0.5 * n, n], [0.0, 0.0, 1.0 * n, n]].repeat(6),
                },
            }
        };
        let root = std::env::temp_dir().join(format!("aktis-merge-worker-{}", std::process::id()));
        let dir = root.join(FOLDER);
        std::fs::create_dir_all(&dir).unwrap();
        let paths = vec![dir.join("a.dump"), dir.join("b.dump")];
        dump(0..4).write(&paths[0]).unwrap();
        dump(4..12).write(&paths[1]).unwrap();

        let merged = spawn_merge(paths.clone(), root.clone(), "0003.png".into())
            .recv()
            .unwrap()
            .unwrap();
        assert_eq!(
            merged,
            Merged {
                spp: 12,
                size: (3, 2),
                tonemapper: aktis_scene::Tonemapper::Agx,
            }
        );
        use crate::render_history::{RenderHistory, float_copy};
        assert!(RenderHistory::path(&root, "0003.png").is_file());
        assert_eq!(
            export::read_exr(&float_copy(&root, "0003.png"))
                .unwrap()
                .size,
            (3, 2)
        );

        // A failure comes back as the error, not a panic.
        let missing = spawn_merge(vec![dir.join("gone.dump")], root.clone(), "0004.png".into());
        assert!(missing.recv().unwrap().is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn tile_dumps_are_found_in_order() {
        let dir = std::env::temp_dir().join(format!("aktis-tile-dumps-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let frame = dir.join("0004.dump");
        for name in [
            "0004.t02.dump",
            "0004.t10.dump",
            "0004.t01.dump",
            "0040.t01.dump",
            "0004.tx.dump",
        ] {
            std::fs::write(dir.join(name), b"").unwrap();
        }
        assert_eq!(tile_file(&frame, 0), dir.join("0004.t01.dump"));
        let found = tile_files(&frame);
        assert_eq!(
            found,
            ["0004.t01.dump", "0004.t02.dump", "0004.t10.dump"].map(|n| dir.join(n))
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
