//! Render dumps in the app (M15 task 6, ADR 0032): which project settings a dump must match
//! ([`dump_hash`]), where a job's dumps go ([`DumpPlan`]) and turning a dump into image
//! files ([`save_images`]). The file format is [`aktis_pt::dump`]. Behaviour:
//! `docs/subsystems/app.md` → "Render dumps".

use std::path::{Path, PathBuf};
use std::time::Duration;

use aktis_pt::denoise::{self, Stamp};
use aktis_pt::dump::Dump;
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

/// Saves `dump`'s image as `format` at `out` (tonemapped with its project's look for the
/// display formats), and as an EXR at `exr_copy` when given; denoised first when `denoise`
/// and this build has OIDN (on this thread: seconds for a large image).
pub fn save_images(
    dump: &Dump,
    out: &Path,
    format: ImageFormat,
    exr_copy: Option<&Path>,
    denoise: bool,
) -> Result<(), String> {
    let project = project_of(dump)?;
    let scene = project
        .timeline
        .scene_at(&project.scene, project.timeline.frame_time(dump.frame));
    let look = Look::of(&scene);
    let input = dump.accumulation.denoise_input(&look, Stamp::default());
    let raw = input.hdr(look.scale());
    let passes = input.pass_layers(look.scale());
    let (image, noisy) = if denoise && denoise::AVAILABLE {
        let d = denoise::denoise(&input).map_err(|e| format!("denoising failed: {e}"))?;
        (d.hdr(look.scale(), &raw), Some(raw))
    } else {
        (raw, None)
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

/// Reads and merges the dumps at `paths` ([`Dump::merge`]).
pub fn merge_files(paths: &[PathBuf]) -> Result<Dump, String> {
    let dumps = paths
        .iter()
        .map(|p| Dump::read(p, true).map_err(|e| format!("{}: {e}", p.display())))
        .collect::<Result<Vec<_>, _>>()?;
    Dump::merge(dumps).map_err(|e| e.to_string())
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
}
