//! The New Project dialog's values and rules (M9 task 5, ADR 0022): per-mode canvas presets,
//! width × height with an aspect lock, frame rate and duration, name and location, an
//! optional world, and "Start from" another project. The dialog itself is
//! `app/home/new_project.rs`; see `docs/subsystems/app.md` → "New Project dialog".

use crate::strings::{fill, tr};
use std::path::{Path, PathBuf};

use aktis_scene::timeline::{DEFAULT_DURATION, DEFAULT_FPS, FPS_CHOICES, Timeline};
use aktis_scene::{Scene, SkyKind};

use crate::output::{Canvas, mode_side};
use crate::project::SelectionSettings;
use crate::project_dir;
use crate::project_file::{PacksSection, ProjectFile, ProjectMode, WorldSection};

/// A named canvas size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preset {
    /// Shown name.
    pub label: &'static str,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

const fn preset(label: &'static str, width: u32, height: u32) -> Preset {
    Preset {
        label,
        width,
        height,
    }
}

/// Image canvases offered (anything else is Custom).
pub fn image_presets() -> [Preset; 9] {
    [
        preset(tr().wallpaper_hd, 1920, 1080),
        preset(tr().wallpaper_qhd, 2560, 1440),
        preset(tr().wallpaper_4k, 3840, 2160),
        preset(tr().ultrawide, 3440, 1440),
        preset(tr().phone, 1170, 2532),
        preset(tr().square, 2048, 2048),
        preset(tr().portrait, 1080, 1350),
        preset(tr().poster_a4_300_dpi, 2480, 3508),
        preset(tr().thumbnail, 1280, 720),
    ]
}

/// Video canvases offered (anything else is Custom).
pub fn video_presets() -> [Preset; 6] {
    [
        preset("720p", 1280, 720),
        preset("1080p", 1920, 1080),
        preset("1440p", 2560, 1440),
        preset("4K", 3840, 2160),
        preset(tr().vertical, 1080, 1920),
        preset(tr().square, 1080, 1080),
    ]
}

/// Shortest and longest duration offered, in seconds.
pub const DURATION_RANGE: (f64, f64) = (0.5, 3600.0);

/// The presets of `mode`.
pub fn presets(mode: ProjectMode) -> Vec<Preset> {
    match mode {
        ProjectMode::Image => image_presets().to_vec(),
        ProjectMode::Video => video_presets().to_vec(),
    }
}

/// The default canvas of `mode` (1920 × 1080 for both).
pub fn default_canvas(mode: ProjectMode) -> (u32, u32) {
    match mode {
        ProjectMode::Image => (image_presets()[0].width, image_presets()[0].height),
        ProjectMode::Video => (video_presets()[1].width, video_presets()[1].height),
    }
}

/// A side clamped for `mode`: 16 to 65 536 for Image, 16 to 16 384 rounded up to even for
/// Video.
pub fn side(mode: ProjectMode, v: u32) -> u32 {
    mode_side(mode, v)
}

/// What the dialog holds.
#[derive(Debug, Clone, PartialEq)]
pub struct NewProject {
    /// Image or Video.
    pub mode: ProjectMode,
    /// Project name (the folder is `<name>.aktis`).
    pub name: String,
    /// Folder the project folder goes into.
    pub location: PathBuf,
    /// Canvas width in pixels.
    pub width: u32,
    /// Canvas height in pixels.
    pub height: u32,
    /// Changing one side changes the other to keep the aspect.
    pub lock_aspect: bool,
    /// Video: frames per second (one of [`FPS_CHOICES`]).
    pub fps: u32,
    /// Video: length in seconds.
    pub duration: f64,
    /// Game folder of the chosen instance; `None` = choose the world later.
    pub instance: Option<PathBuf>,
    /// Chosen save folder.
    pub world: Option<PathBuf>,
    /// Project or template (M21 task 3) to take the world, packs, engine, lighting,
    /// variants and output from; `None` = blank.
    pub start_from: Option<PathBuf>,
}

impl NewProject {
    /// A dialog for `mode` in `location`, named "Untitled" (or "Untitled 2" … when taken).
    pub fn new(mode: ProjectMode, location: PathBuf) -> Self {
        let (width, height) = default_canvas(mode);
        Self {
            name: free_name(&location, tr().untitled),
            mode,
            location,
            width,
            height,
            lock_aspect: false,
            fps: DEFAULT_FPS,
            duration: DEFAULT_DURATION,
            instance: None,
            world: None,
            start_from: None,
        }
    }

    /// Switches mode: the canvas becomes the mode's default unless it's one of its presets
    /// or (Video) already even.
    pub fn set_mode(&mut self, mode: ProjectMode) {
        if mode == self.mode {
            return;
        }
        self.mode = mode;
        let fits = (side(mode, self.width), side(mode, self.height)) == (self.width, self.height);
        if !fits {
            (self.width, self.height) = default_canvas(mode);
        }
    }

    /// The preset matching the canvas, if any.
    pub fn preset(&self) -> Option<Preset> {
        presets(self.mode)
            .iter()
            .copied()
            .find(|p| (p.width, p.height) == (self.width, self.height))
    }

    /// Takes a preset's size.
    pub fn set_preset(&mut self, p: Preset) {
        self.width = p.width;
        self.height = p.height;
    }

    fn canvas(&self) -> Canvas {
        Canvas::new(self.width, self.height)
    }

    fn set_canvas(&mut self, c: Canvas) {
        (self.width, self.height) = c.size();
    }

    /// Sets the width (clamped for the mode); with the aspect locked the height follows.
    pub fn set_width(&mut self, width: u32) {
        self.set_canvas(self.canvas().with_width(width, self.lock_aspect, self.mode));
    }

    /// Sets the height (clamped for the mode); with the aspect locked the width follows.
    pub fn set_height(&mut self, height: u32) {
        self.set_canvas(
            self.canvas()
                .with_height(height, self.lock_aspect, self.mode),
        );
    }

    /// Takes a template's mode, canvas, frame rate and length (picking it in Start from).
    pub fn take_template(&mut self, template: &ProjectFile) {
        self.mode = template.mode;
        (self.width, self.height) = template.canvas.clamped_for(template.mode).size();
        if template.mode == ProjectMode::Video {
            if FPS_CHOICES.contains(&template.timeline.fps) {
                self.fps = template.timeline.fps;
            }
            self.duration = template
                .timeline
                .duration
                .clamp(DURATION_RANGE.0, DURATION_RANGE.1);
        }
    }

    /// Landscape ↔ portrait.
    pub fn swap(&mut self) {
        self.set_canvas(self.canvas().swapped());
    }

    /// "16:9", "4:5", or "2.39:1" when the reduced ratio is long.
    pub fn aspect_label(&self) -> String {
        self.canvas().aspect_label()
    }

    /// The project folder Create makes.
    pub fn target(&self) -> PathBuf {
        project_dir::folder_path(&self.location, &self.name)
    }

    /// Why Create can't go ahead yet, if anything stops it.
    pub fn problem(&self) -> Option<String> {
        if self.name.trim().is_empty() {
            return Some(tr().give_the_project_a_name.to_owned());
        }
        if self.location.as_os_str().is_empty() {
            return Some(tr().choose_where_to_save_it.to_owned());
        }
        let target = self.target();
        if target.exists() {
            return Some(fill(tr().already_exists, &[("target", &target.display())]));
        }
        None
    }

    /// The new project. `base` is the "Start from" project or template (its world, packs,
    /// engine, lighting, variants and output are taken; its camera, timeline and views
    /// aren't). `world` and `packs` are
    /// what the dialog's instance and world give (`None` = no world chosen); with a world
    /// chosen they win over `base`'s unless it's the same save, whose selection is kept.
    pub fn build(
        &self,
        base: Option<&ProjectFile>,
        world: Option<(WorldSection, PacksSection)>,
    ) -> ProjectFile {
        let mut file = ProjectFile {
            mode: self.mode,
            ..ProjectFile::default()
        };
        // New projects get the physical sky (M12); files without a model keep Preetham.
        file.scene.sky.model = SkyKind::Nishita;
        // and noise waves (M13); files without `[water]` keep still water.
        file.scene.water.waves = aktis_scene::WaveMode::Noise;
        // and refractive glass, subsurface leaves and plants (M14); files without
        // `[[materials]]` keep pass-through glass.
        file.scene.materials = aktis_scene::MaterialOverride::new_project_defaults();
        if let Some(base) = base {
            file.world = base.world.clone();
            file.packs = base.packs.clone();
            file.engine = base.engine.clone();
            file.scene = Scene {
                camera: Scene::default().camera,
                ..base.scene.clone()
            };
            file.variants = base.variants.clone();
            file.output = base.output.clone();
        }
        match world {
            Some((w, p)) if base.is_some_and(|b| b.world.save == w.save) => {
                // Same world as the base: keep its centre and radius, take the panel's packs.
                file.packs = p;
            }
            Some((w, p)) => {
                file.world = w;
                file.packs = p;
            }
            None if base.is_none() => {}
            None => {
                // "None" chosen while starting from a project: no world.
                file.world = WorldSection::default();
                file.packs = PacksSection::default();
            }
        }
        file.canvas = Canvas::new(side(self.mode, self.width), side(self.mode, self.height));
        if self.mode == ProjectMode::Video {
            let duration = self.duration.clamp(DURATION_RANGE.0, DURATION_RANGE.1);
            file.timeline = Timeline {
                fps: if FPS_CHOICES.contains(&self.fps) {
                    self.fps
                } else {
                    DEFAULT_FPS
                },
                duration,
                in_point: 0.0,
                out_point: duration,
                ..Timeline::default()
            };
        }
        file.normalized()
    }
}

/// `[world]` and `[packs]` for a save chosen in the dialog: the instance's jar, the panel's
/// radius, far radius, budget, Y range, texture cap and look (centre at spawn), and the
/// instance's enabled packs (highest priority first).
pub fn world_sections(
    game_folder: &Path,
    jar: &Path,
    save: &Path,
    selection: &SelectionSettings,
    max_texture_size: u32,
    look: crate::world_look::WorldLook,
    enabled_packs: &[PathBuf],
) -> (WorldSection, PacksSection) {
    let mut world = WorldSection {
        game_folder: Some(game_folder.to_owned()),
        jar: Some(jar.to_owned()),
        save: Some(save.to_owned()),
        max_texture_size,
        ..WorldSection::default()
    };
    world.set_look(look);
    world.set_selection(&SelectionSettings {
        center: None,
        ..selection.clone()
    });
    let packs = PacksSection {
        enabled: enabled_packs.to_vec(),
    };
    (world, packs)
}

/// `stem`, or `"<stem> 2"`, `"<stem> 3"` … whichever has no project folder in `location`.
pub fn free_name(location: &Path, stem: &str) -> String {
    if !project_dir::folder_path(location, stem).exists() {
        return stem.to_owned();
    }
    (2..)
        .map(|n| format!("{stem} {n}"))
        .find(|n| !project_dir::folder_path(location, n).exists())
        .expect("some number is free")
}

/// The default location: `~/Aktis Projects`.
pub fn default_location() -> PathBuf {
    std::env::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Aktis Projects")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::{MIN_SIDE, max_side};
    use crate::world_look::{UnknownBlocksChoice, WorldLook};
    use aktis_scene::timeline::{Interp, Key, Property, Value};

    /// Every preset's sides are already valid for its mode.
    fn presets_are_valid() -> bool {
        [ProjectMode::Image, ProjectMode::Video].iter().all(|&m| {
            presets(m).iter().all(|p| {
                (side(m, p.width), side(m, p.height)) == (p.width, p.height)
                    && (MIN_SIDE..=max_side(m)).contains(&p.width)
            })
        })
    }

    #[test]
    fn presets_fit_their_mode() {
        assert!(presets_are_valid());
        assert_eq!(default_canvas(ProjectMode::Image), (1920, 1080));
        assert_eq!(default_canvas(ProjectMode::Video), (1920, 1080));
        assert_eq!(side(ProjectMode::Image, 2481), 2481);
        assert_eq!(side(ProjectMode::Video, 2481), 2482);
        assert_eq!(side(ProjectMode::Video, 1), MIN_SIDE);
    }

    #[test]
    fn canvas_editing() {
        let mut d = NewProject::new(ProjectMode::Image, PathBuf::from("/nowhere"));
        assert_eq!(d.preset().map(|p| p.label), Some("Wallpaper HD"));
        assert_eq!(d.aspect_label(), "16:9");
        d.set_width(1001);
        assert_eq!((d.width, d.height), (1001, 1080), "unlocked: height stays");
        assert_eq!(d.preset(), None);
        d.lock_aspect = true;
        d.set_width(2002);
        assert_eq!(d.height, 2160, "locked: height follows");
        d.set_height(1080);
        assert_eq!(d.width, 1001);
        d.set_preset(image_presets()[7]);
        assert_eq!(
            d.aspect_label(),
            "0.71:1",
            "A4: 620:877 reads better as a decimal"
        );
        d.swap();
        assert_eq!((d.width, d.height), (3508, 2480));
        d.set_preset(image_presets()[3]);
        assert_eq!(
            d.aspect_label(),
            "2.39:1",
            "43:18 reads better as a decimal"
        );
        d.width = 2400;
        d.height = 1003;
        assert_eq!(d.aspect_label(), "2.39:1", "long ratios as decimals");

        // Video: sides stay even, and an odd Image canvas resets on the switch.
        d.width = 1001;
        d.set_mode(ProjectMode::Video);
        assert_eq!((d.width, d.height), (1920, 1080));
        d.lock_aspect = false;
        d.set_width(1279);
        assert_eq!(d.width, 1280);
        d.set_mode(ProjectMode::Image);
        assert_eq!(d.width, 1280, "even sizes fit Image too");
    }

    #[test]
    fn names_and_problems() {
        let dir = std::env::temp_dir().join(format!("aktis-newproject-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Untitled.aktis")).unwrap();
        std::fs::create_dir_all(dir.join("Untitled 2.aktis")).unwrap();
        let mut d = NewProject::new(ProjectMode::Video, dir.clone());
        assert_eq!(d.name, "Untitled 3");
        assert_eq!(d.target(), dir.join("Untitled 3.aktis"));
        assert_eq!(d.problem(), None);
        d.name = "Untitled".to_owned();
        assert!(d.problem().unwrap().contains("already exists"));
        d.name = "  ".to_owned();
        assert_eq!(d.problem().as_deref(), Some("Give the project a name."));
        d.name = "Shot".to_owned();
        d.location = PathBuf::new();
        assert!(d.problem().is_some());
        assert!(default_location().ends_with("Aktis Projects"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn build_takes_what_the_dialog_says() {
        let mut d = NewProject::new(ProjectMode::Video, PathBuf::from("/p"));
        d.fps = 60;
        d.duration = 4.0;
        d.width = 1080;
        d.height = 1920;
        let blank = d.build(None, None);
        assert_eq!(blank.mode, ProjectMode::Video);
        assert_eq!(blank.canvas.size(), (1080, 1920));
        assert_eq!(
            (
                blank.timeline.fps,
                blank.timeline.duration,
                blank.timeline.out_point
            ),
            (60, 4.0, 4.0)
        );
        assert_eq!(blank.world, WorldSection::default());
        assert_eq!(
            blank.scene.sky.model,
            SkyKind::Nishita,
            "new projects: physical sky"
        );
        assert_eq!(
            blank.scene.water.waves,
            aktis_scene::WaveMode::Noise,
            "new projects: noise waves"
        );
        assert_eq!(
            blank.scene.materials,
            aktis_scene::MaterialOverride::new_project_defaults(),
            "new projects: refractive glass, subsurface leaves and plants"
        );

        // Start from another project: its world, packs, engine and lighting, not its camera,
        // timeline or views.
        let mut base = ProjectFile::default();
        base.world.save = Some(PathBuf::from("/saves/Test"));
        base.world.center = Some([100, 200]);
        base.packs.enabled = vec![PathBuf::from("/packs/a.zip")];
        base.engine.spp = 4096;
        base.scene.sun.altitude = 5.0;
        base.scene.camera.position.x = 999.0;
        base.timeline.track_mut(Property::SunAltitude).set_key(Key {
            time: 1.0,
            value: Value::Scalar(1.0),
            interp: Interp::Linear,
            in_handle: None,
            out_handle: None,
        });
        d.mode = ProjectMode::Image;
        let from = d.build(Some(&base), None);
        assert!(from.scene.materials.is_empty(), "the base's materials");
        assert_eq!(from.mode, ProjectMode::Image);
        assert_eq!(from.world, WorldSection::default(), "None chosen: no world");
        assert_eq!(from.engine.spp, 4096);
        assert_eq!(from.scene.sun.altitude, 5.0);
        assert_eq!(
            from.scene.sky.model,
            SkyKind::Preetham,
            "the base's sky, as its other lighting"
        );
        assert_eq!(from.scene.camera, Scene::default().camera);
        assert_eq!(from.timeline, Timeline::default());

        // The same world as the base keeps its centre; another world replaces it.
        let sel = SelectionSettings::default();
        let same = world_sections(
            Path::new("/g"),
            Path::new("/g/c.jar"),
            Path::new("/saves/Test"),
            &sel,
            64,
            Default::default(),
            &[],
        );
        let kept = d.build(Some(&base), Some(same));
        assert_eq!(kept.world.center, Some([100, 200]));
        assert!(kept.packs.enabled.is_empty(), "the instance's packs");
        let other = world_sections(
            Path::new("/g"),
            Path::new("/g/c.jar"),
            Path::new("/saves/New"),
            &sel,
            64,
            WorldLook {
                biome_blend: 5,
                unknown_blocks: UnknownBlocksChoice::Hide,
                ..WorldLook::default()
            },
            &[PathBuf::from("/p.zip")],
        );
        let replaced = d.build(Some(&base), Some(other));
        assert_eq!(replaced.world.save, Some(PathBuf::from("/saves/New")));
        assert_eq!(replaced.world.center, None, "spawn");
        assert_eq!(replaced.world.max_texture_size, 64);
        assert_eq!(replaced.world.biome_blend, 5);
        assert_eq!(replaced.world.unknown_blocks, UnknownBlocksChoice::Hide);
        assert_eq!(replaced.packs.enabled, [PathBuf::from("/p.zip")]);
    }
}
