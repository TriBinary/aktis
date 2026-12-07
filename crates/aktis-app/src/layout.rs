//! Dockable workspace panels (M21 task 7a, ADR 0048): the panes of the Image workspace and
//! Video › Animate, their default arrangement, and one saved layout per mode
//! (`egui_dock`). Drawing the panes is in `app/workspace/dock.rs`. Behaviour:
//! `docs/subsystems/app.md` → "Workspace layout".

use crate::strings::tr;
use egui_dock::{DockState, NodeIndex};
use serde::{Deserialize, Serialize};

use crate::project_file::ProjectMode;

/// A dockable pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Pane {
    /// The Project panel (world, packs, engine).
    Project,
    /// Image: the views and variants; Video: the camera moves.
    Views,
    /// The Inspector.
    Inspector,
    /// Image: the Renders strip; Video: the timeline.
    Bottom,
    /// The viewport; always open.
    Viewport,
}

impl Pane {
    /// Every pane, in the Window menu's order.
    pub const ALL: [Self; 5] = [
        Self::Project,
        Self::Views,
        Self::Inspector,
        Self::Bottom,
        Self::Viewport,
    ];

    /// Whether the pane can be closed (all but the viewport).
    pub fn closable(self) -> bool {
        self != Self::Viewport
    }

    /// Its tab title in `mode`.
    pub fn title(self, mode: ProjectMode) -> &'static str {
        match (self, mode) {
            (Self::Project, _) => tr().project,
            (Self::Views, ProjectMode::Image) => tr().views,
            (Self::Views, ProjectMode::Video) => tr().camera_moves,
            (Self::Inspector, _) => tr().inspector,
            (Self::Bottom, ProjectMode::Image) => tr().renders,
            (Self::Bottom, ProjectMode::Video) => tr().timeline,
            (Self::Viewport, _) => tr().viewport,
        }
    }
}

/// The default layout of `mode`: the bottom pane under everything, Project above Views on
/// the left, the Inspector on the right and the viewport in the middle, as before M21.
pub fn default_layout(mode: ProjectMode) -> DockState<Pane> {
    // A split's fraction is its first (left or top) child's share of the area.
    let mut state = DockState::new(vec![Pane::Viewport]);
    let tree = state.main_surface_mut();
    let bottom = match mode {
        ProjectMode::Image => 0.82,
        ProjectMode::Video => 0.7,
    };
    let [top, _] = tree.split_below(NodeIndex::root(), bottom, vec![Pane::Bottom]);
    let [middle, left] = tree.split_left(top, 0.2, vec![Pane::Project]);
    tree.split_right(middle, 0.76, vec![Pane::Inspector]);
    tree.split_below(left, 0.55, vec![Pane::Views]);
    state
}

/// Whether `pane` is open in `state`.
pub fn is_open(state: &DockState<Pane>, pane: Pane) -> bool {
    state.find_tab(&pane).is_some()
}

/// Opens a closed `pane` again on its default side of the whole area; does nothing when it's
/// open.
pub fn reopen(state: &mut DockState<Pane>, pane: Pane) {
    if is_open(state, pane) {
        return;
    }
    let tree = state.main_surface_mut();
    if tree.is_empty() {
        tree.push_to_first_leaf(pane);
        return;
    }
    let root = NodeIndex::root();
    match pane {
        // The first (left or top) child takes the fraction.
        Pane::Project | Pane::Views => tree.split_left(root, 0.2, vec![pane]),
        Pane::Inspector => tree.split_right(root, 0.78, vec![pane]),
        Pane::Bottom | Pane::Viewport => tree.split_below(root, 0.78, vec![pane]),
    };
}

/// Whether a saved layout can be used: every pane at most once, the viewport present and
/// no floating windows (the workspace allows none).
pub fn is_valid(state: &DockState<Pane>) -> bool {
    let mut seen = Vec::new();
    for (_, pane) in state.iter_all_tabs() {
        if seen.contains(pane) {
            return false;
        }
        seen.push(*pane);
    }
    seen.contains(&Pane::Viewport) && state.surfaces_count() == 1
}

/// The version of the saved layouts: layouts saved with another one are dropped, so a
/// change to the panes or the default arrangement starts from the new default.
const LAYOUT_VERSION: u32 = 1;

/// The layouts kept in `app.ron`, one per mode; `None` uses the default.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Layouts {
    /// [`LAYOUT_VERSION`] when written (0 when missing).
    version: u32,
    image: Option<DockState<Pane>>,
    video: Option<DockState<Pane>>,
}

impl std::fmt::Debug for Layouts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Layouts")
            .field("image", &self.image.is_some())
            .field("video", &self.video.is_some())
            .finish()
    }
}

impl Layouts {
    fn slot(&mut self, mode: ProjectMode) -> &mut Option<DockState<Pane>> {
        if self.version != LAYOUT_VERSION {
            *self = Self {
                version: LAYOUT_VERSION,
                ..Self::default()
            };
        }
        match mode {
            ProjectMode::Image => &mut self.image,
            ProjectMode::Video => &mut self.video,
        }
    }

    /// Takes `mode`'s layout out to draw it (the default when none is saved or the saved
    /// one isn't usable); [`Self::put`] gives it back.
    pub fn take(&mut self, mode: ProjectMode) -> DockState<Pane> {
        self.slot(mode)
            .take()
            .filter(is_valid)
            .unwrap_or_else(|| default_layout(mode))
    }

    /// Stores `mode`'s layout.
    pub fn put(&mut self, mode: ProjectMode, state: DockState<Pane>) {
        *self.slot(mode) = Some(state);
    }

    /// Window › Reset Layout: `mode` goes back to the default.
    pub fn reset(&mut self, mode: ProjectMode) {
        *self.slot(mode) = None;
    }

    /// Runs `f` on `mode`'s layout.
    pub fn with<T>(&mut self, mode: ProjectMode, f: impl FnOnce(&mut DockState<Pane>) -> T) -> T {
        let mut state = self.take(mode);
        let out = f(&mut state);
        self.put(mode, state);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panes(state: &DockState<Pane>) -> Vec<Pane> {
        let mut p: Vec<Pane> = state.iter_all_tabs().map(|(_, p)| *p).collect();
        p.sort_by_key(|p| Pane::ALL.iter().position(|q| q == p));
        p
    }

    /// The share of the whole area `pane`'s leaf gets.
    fn share(state: &DockState<Pane>, pane: Pane) -> f32 {
        use egui_dock::Node;
        let tree = state.main_surface();
        let (mut node, _) = state.find_main_surface_tab(&pane).unwrap();
        let mut share = 1.0;
        while let Some(parent) = node.parent() {
            if let Node::Horizontal(s) | Node::Vertical(s) = &tree[parent] {
                share *= if node.is_left() {
                    s.fraction
                } else {
                    1.0 - s.fraction
                };
            }
            node = parent;
        }
        share
    }

    /// The viewport gets most of the area, the side panes a slice, as before M21.
    #[test]
    fn the_viewport_takes_most_of_the_default_area() {
        for mode in [ProjectMode::Image, ProjectMode::Video] {
            let state = default_layout(mode);
            let viewport = share(&state, Pane::Viewport);
            assert!(viewport > 0.4, "{mode:?}: viewport {viewport}");
            for pane in [Pane::Project, Pane::Views, Pane::Inspector, Pane::Bottom] {
                let s = share(&state, pane);
                assert!((0.05..0.31).contains(&s), "{mode:?}: {pane:?} takes {s}");
            }
            let total: f32 = Pane::ALL.iter().map(|p| share(&state, *p)).sum();
            assert!((total - 1.0).abs() < 1e-5);
        }
        // A reopened side pane takes a slice too.
        let mut state = default_layout(ProjectMode::Image);
        let path = state.find_tab(&Pane::Project).unwrap();
        state.remove_tab(path);
        reopen(&mut state, Pane::Project);
        assert!(share(&state, Pane::Project) < 0.31);
    }

    #[test]
    fn the_default_layouts_hold_every_pane_once() {
        for mode in [ProjectMode::Image, ProjectMode::Video] {
            let state = default_layout(mode);
            assert!(is_valid(&state));
            assert_eq!(panes(&state), Pane::ALL.to_vec());
        }
        assert_eq!(Pane::Bottom.title(ProjectMode::Image), "Renders");
        assert_eq!(Pane::Bottom.title(ProjectMode::Video), "Timeline");
        assert!(!Pane::Viewport.closable());
        assert!(Pane::Inspector.closable());
    }

    #[test]
    fn a_closed_pane_reopens_once() {
        let mut state = default_layout(ProjectMode::Image);
        let path = state.find_tab(&Pane::Inspector).unwrap();
        state.remove_tab(path);
        assert!(!is_open(&state, Pane::Inspector));
        reopen(&mut state, Pane::Inspector);
        reopen(&mut state, Pane::Inspector);
        assert_eq!(panes(&state), Pane::ALL.to_vec());
        assert!(is_valid(&state));
    }

    #[test]
    fn unusable_layouts_fall_back_to_the_default() {
        let mut layouts = Layouts::default();
        layouts.put(ProjectMode::Image, DockState::new(vec![Pane::Project]));
        assert_eq!(
            panes(&layouts.take(ProjectMode::Image)),
            Pane::ALL.to_vec(),
            "no viewport"
        );
        layouts.put(
            ProjectMode::Video,
            DockState::new(vec![Pane::Viewport, Pane::Viewport]),
        );
        assert!(is_valid(&layouts.take(ProjectMode::Video)));
    }

    /// Layouts go into `app.ron`: one per mode, read back as written, and Reset clears one.
    #[test]
    fn layouts_round_trip_through_ron_per_mode() {
        let mut layouts = Layouts::default();
        layouts.with(ProjectMode::Video, |s| {
            let path = s.find_tab(&Pane::Project).unwrap();
            s.remove_tab(path);
        });
        let text = ron::ser::to_string(&layouts).unwrap();
        let mut back: Layouts = ron::from_str(&text).unwrap();
        let video = back.take(ProjectMode::Video);
        assert!(!is_open(&video, Pane::Project));
        assert!(is_open(&video, Pane::Viewport));
        assert!(back.image.is_none(), "untouched modes keep no layout");
        back.put(ProjectMode::Video, video);
        back.reset(ProjectMode::Video);
        assert!(is_open(&back.take(ProjectMode::Video), Pane::Project));
        // Older app.ron files have no layouts.
        let old: Layouts = ron::from_str("()").unwrap();
        assert!(old.image.is_none() && old.video.is_none());
        // Layouts of another version are dropped.
        let mut stale = Layouts::default();
        stale.put(ProjectMode::Image, DockState::new(vec![Pane::Viewport]));
        stale.version = LAYOUT_VERSION + 1;
        assert!(is_open(&stale.take(ProjectMode::Image), Pane::Inspector));
    }
}
