//! Copy settings between projects (M21 task 4; behaviour studied in Chunky's
//! `SettingsExport`, re-implemented): File › Copy Settings From… takes chosen groups of
//! settings from another project. Behaviour: `docs/subsystems/app.md` → "Copy settings".

use crate::project_file::{ProjectFile, ProjectMode};
use crate::strings::tr;

/// A group of settings that can be copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    /// `[camera]`: placement and lens (not camera keys).
    Camera,
    /// `[sun]` and `[sky]`.
    Sky,
    /// `[water]`.
    Water,
    /// `[fog]`.
    Fog,
    /// `[[materials]]`.
    Materials,
    /// `[post]`: exposure, tonemapping, light groups.
    Post,
    /// `[engine]` without the shader pack and its options: engine, samples, bounces, PBR,
    /// denoise, lighting, snapshots and dumps.
    Render,
    /// `[output]` (Video projects).
    Output,
}

impl Group {
    /// Every group, in the dialog's order.
    pub const ALL: [Self; 8] = [
        Self::Camera,
        Self::Sky,
        Self::Water,
        Self::Fog,
        Self::Materials,
        Self::Post,
        Self::Render,
        Self::Output,
    ];

    /// The dialog's label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Camera => tr().camera,
            Self::Sky => tr().sun_and_sky,
            Self::Water => tr().water,
            Self::Fog => tr().fog,
            Self::Materials => tr().materials,
            Self::Post => tr().post,
            Self::Render => tr().render,
            Self::Output => tr().output,
        }
    }

    /// Whether the group can be copied between projects of these modes: Output only from
    /// one Video project to another.
    pub fn applies(self, target: ProjectMode, source: ProjectMode) -> bool {
        self != Self::Output || (target == ProjectMode::Video && source == ProjectMode::Video)
    }

    /// Ticked when the dialog opens: everything but the camera and the output.
    pub fn on_by_default(self) -> bool {
        !matches!(self, Self::Camera | Self::Output)
    }
}

/// The Copy Settings dialog's state.
#[derive(Debug, Clone)]
pub struct Dialog {
    /// The project picked to copy from.
    pub source: Option<std::path::PathBuf>,
    /// It as read, or why it couldn't be.
    pub read: Option<Result<ProjectFile, String>>,
    /// Ticks, in [`Group::ALL`] order.
    pub on: [bool; Group::ALL.len()],
}

impl Default for Dialog {
    fn default() -> Self {
        Self {
            source: None,
            read: None,
            on: Group::ALL.map(Group::on_by_default),
        }
    }
}

impl Dialog {
    /// The ticked groups that apply from the source to a `target` project.
    pub fn chosen(&self, target: ProjectMode) -> Vec<Group> {
        let Some(Ok(source)) = &self.read else {
            return Vec::new();
        };
        Group::ALL
            .into_iter()
            .zip(self.on)
            .filter(|&(g, on)| on && g.applies(target, source.mode))
            .map(|(g, _)| g)
            .collect()
    }
}

/// Copies `groups` from `source` into `target`; everything else in `target` stays. Groups
/// that don't apply to the two modes are skipped.
pub fn copy(target: &mut ProjectFile, source: &ProjectFile, groups: &[Group]) {
    for &g in groups {
        if !g.applies(target.mode, source.mode) {
            continue;
        }
        let (t, s) = (&mut target.scene, &source.scene);
        match g {
            Group::Camera => t.camera = s.camera.clone(),
            Group::Sky => {
                t.sun = s.sun.clone();
                t.sky = s.sky.clone();
            }
            Group::Water => t.water = s.water.clone(),
            Group::Fog => t.fog = s.fog.clone(),
            Group::Materials => t.materials = s.materials.clone(),
            Group::Post => t.post = s.post,
            Group::Render => {
                let shader_pack = target.engine.shader_pack.take();
                let shader_options = std::mem::take(&mut target.engine.shader_options);
                target.engine = source.engine.clone();
                target.engine.shader_pack = shader_pack;
                target.engine.shader_options = shader_options;
            }
            Group::Output => target.output = source.output.clone(),
        }
    }
}

#[cfg(test)]
mod tests;
