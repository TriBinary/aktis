//! Several open projects (M21 task 7b, ADR 0049): up to [`MAX_PROJECTS`] tabs in the
//! workspace bar. Only the front project lives in `AktisApp`'s fields and has its world on
//! the GPU; each back project is kept as a [`BackProject`] (its project file as Save would
//! write it, plus what the file doesn't hold: undo history, the unsaved-changes baseline,
//! the render queue, the playhead, the render history). Switching parks the front project
//! and opens the back one the way Open does, so the world reloads unless it's the same.
//! No switching while a render runs. Behaviour: `docs/subsystems/app.md` → "Open projects".

use super::*;
use crate::history::History;
use crate::strings::{fill, tr};

/// Most projects open at once.
pub(in crate::app) const MAX_PROJECTS: usize = 8;

/// The open projects' slots, in tab order: the front one is `None` (its state is the
/// app's), the others hold a `T`.
#[derive(Debug)]
pub(in crate::app) struct Tabs<T> {
    slots: Vec<Option<T>>,
    front: usize,
}

impl<T> Default for Tabs<T> {
    fn default() -> Self {
        Self {
            slots: vec![None],
            front: 0,
        }
    }
}

impl<T> Tabs<T> {
    /// Open projects, the front one included.
    pub(in crate::app) fn len(&self) -> usize {
        self.slots.len()
    }

    /// The front project's tab.
    pub(in crate::app) fn front(&self) -> usize {
        self.front
    }

    /// Whether no more projects can be opened.
    pub(in crate::app) fn is_full(&self) -> bool {
        self.slots.len() >= MAX_PROJECTS
    }

    /// The tabs in order: `None` for the front project, else the back project.
    pub(in crate::app) fn iter(&self) -> impl Iterator<Item = Option<&T>> {
        self.slots.iter().map(Option::as_ref)
    }

    /// The first back project `f` accepts.
    pub(in crate::app) fn find(&self, f: impl Fn(&T) -> bool) -> Option<usize> {
        self.slots.iter().position(|s| s.as_ref().is_some_and(&f))
    }

    /// Opening another project: the front one (`parked`) goes to the back and a new front
    /// tab follows it.
    pub(in crate::app) fn open_new(&mut self, parked: T) {
        self.slots[self.front] = Some(parked);
        self.front += 1;
        self.slots.insert(self.front, None);
    }

    /// Brings tab `i` to the front, parking the front project (`parked`) in its place;
    /// returns the project to restore.
    pub(in crate::app) fn switch(&mut self, i: usize, parked: T) -> T {
        assert_ne!(i, self.front, "switching to the front tab");
        self.slots[self.front] = Some(parked);
        let back = self.slots[i].take().expect("a back tab");
        self.front = i;
        back
    }

    /// Closes back tab `i` and returns its project.
    pub(in crate::app) fn close_back(&mut self, i: usize) -> T {
        assert_ne!(i, self.front, "closing the front tab");
        let back = self.slots.remove(i).expect("a back tab");
        if i < self.front {
            self.front -= 1;
        }
        back
    }

    /// Closes the front tab; the next tab (or else the one before) comes to the front and
    /// its project is returned to restore. `None` when it's the only tab.
    pub(in crate::app) fn close_front(&mut self) -> Option<T> {
        if self.slots.len() < 2 {
            return None;
        }
        self.slots.remove(self.front);
        if self.front == self.slots.len() {
            self.front -= 1;
        }
        self.slots[self.front].take()
    }
}

/// An open project behind the front one, as it was when it went to the back.
pub(in crate::app) struct BackProject {
    /// Its state as a project file (`AktisApp::project_snapshot`).
    file: ProjectFile,
    path: Option<PathBuf>,
    baseline: Option<ProjectFile>,
    world_override: Option<(WorldSection, PacksSection)>,
    history: History,
    queue: RenderQueue,
    queue_written: Option<(PathBuf, RenderQueue)>,
    playhead: f64,
    camera_override: CameraOverride,
    image: workspace::ImageState,
    video_page: VideoPage,
    notes: Vec<(bool, String)>,
}

impl BackProject {
    /// Its tab's name.
    pub(in crate::app) fn name(&self) -> String {
        project_dir::display_name(self.path.as_deref())
    }

    /// Whether it has unsaved changes (as `AktisApp::has_unsaved_changes` judges the front).
    pub(in crate::app) fn unsaved(&self) -> bool {
        match &self.baseline {
            Some(file) => self.file != *file,
            None if self.path.is_some() => true,
            None => timeline_has_keys(&self.file.timeline) || !self.queue.jobs.is_empty(),
        }
    }

    /// Whether it's the project at `file`.
    fn is_file(&self, file: &Path) -> bool {
        self.path.as_deref() == Some(file)
    }
}

impl AktisApp {
    /// Whether opening another project keeps this one open in a tab: a saved project, or an
    /// untitled one with work in it. An untitled, untouched project is replaced.
    pub(in crate::app) fn keeps_front(&self) -> bool {
        self.project_path.is_some() || self.has_unsaved_changes()
    }

    /// Moves the front project's state out into a [`BackProject`]. A saved project with
    /// unsaved changes is autosaved at once (back projects don't autosave).
    fn park(&mut self) -> BackProject {
        let file = self.project_snapshot();
        if self.project_path.is_some()
            && self.has_unsaved_changes()
            && let Some(path) = crate::autosave::path_for(self.project_path.as_deref())
            && let Err(e) = crate::autosave::write(&path, &file)
        {
            log::warn!("autosave: {e:#}");
        }
        self.playback.pause();
        self.image.drop_full_textures();
        let history = History::new(
            &self.scene,
            &self.timeline,
            self.canvas,
            &self.views,
            &self.variants,
        );
        BackProject {
            file,
            path: self.project_path.take(),
            baseline: self.project_baseline.take(),
            world_override: self.world_override.take(),
            history: std::mem::replace(&mut self.history, history),
            queue: std::mem::take(&mut self.queue),
            queue_written: self.queue_written.take(),
            playhead: self.playhead,
            camera_override: std::mem::take(&mut self.camera_override),
            image: std::mem::take(&mut self.image),
            video_page: std::mem::take(&mut self.video_page),
            notes: std::mem::take(&mut self.project_notes),
        }
    }

    /// Brings a back project to the front: opened as Open does (its world loads unless it's
    /// the one on screen), then its undo history, baseline, queue and the rest put back.
    fn restore(&mut self, back: BackProject) {
        self.apply_project(back.file, back.path.clone(), true);
        self.project_path = back.path;
        self.project_baseline = back.baseline;
        self.world_override = back.world_override;
        self.history = back.history;
        self.queue = back.queue;
        self.queue_written = back.queue_written;
        self.playhead = back.playhead;
        self.camera_override = back.camera_override;
        self.image = back.image;
        self.video_page = back.video_page;
        self.project_notes = back.notes;
        self.screen = Screen::Workspace;
    }

    /// Before a project opens in front: keeps the front project in a tab when it's worth
    /// keeping. Returns `false` (with a note) when the tabs are full.
    pub(in crate::app) fn make_room_for_project(&mut self) -> bool {
        if !self.keeps_front() {
            return true;
        }
        if self.tabs.is_full() {
            self.project_notes = vec![(
                false,
                fill(
                    tr().projects_are_open_close_one_first,
                    &[("max_projects", &MAX_PROJECTS)],
                ),
            )];
            return false;
        }
        let parked = self.park();
        self.tabs.open_new(parked);
        true
    }

    /// Whether the project at `file` is open in front (`Some(true)`), in a back tab (its
    /// index), or not at all.
    pub(in crate::app) fn open_tab_of(&self, file: &Path) -> Option<Option<usize>> {
        if self.project_path.as_deref() == Some(file) {
            return Some(None);
        }
        self.tabs.find(|b| b.is_file(file)).map(Some)
    }

    /// Brings tab `i` to the front. Not while a render runs.
    pub(in crate::app) fn switch_project(&mut self, i: usize) {
        if i == self.tabs.front() {
            self.screen = Screen::Workspace;
            return;
        }
        if self.job_active() {
            self.project_notes = vec![(false, tr().a_render_is_running.to_owned())];
            return;
        }
        let parked = self.park();
        let back = self.tabs.switch(i, parked);
        self.restore(back);
    }

    /// The × on tab `i`: a back project without unsaved changes closes at once; the front
    /// one (or a back one with changes, brought to the front first) asks to save as New and
    /// Open used to.
    pub(in crate::app) fn request_close_project(&mut self, i: usize) {
        if self.job_active() {
            self.project_notes = vec![(false, tr().a_render_is_running.to_owned())];
            return;
        }
        if i != self.tabs.front() {
            let unsaved = self
                .tabs
                .iter()
                .nth(i)
                .flatten()
                .is_some_and(BackProject::unsaved);
            if !unsaved {
                self.tabs.close_back(i);
                return;
            }
            self.switch_project(i);
        }
        if self.has_unsaved_changes() {
            self.confirm = Some(ReplaceProject::Close);
        } else {
            self.close_front_project();
        }
    }

    /// Closes the front project (after "Save changes?"); the next tab comes to the front.
    pub(in crate::app) fn close_front_project(&mut self) {
        match self.tabs.close_front() {
            Some(back) => self.restore(back),
            None => {
                self.autosaver.reset();
                self.reset_untitled();
                self.image = Default::default();
                self.queue = RenderQueue::default();
                self.queue_written = None;
                self.screen = Screen::Home;
            }
        }
    }

    /// Whether a back project has unsaved changes.
    pub(in crate::app) fn any_back_unsaved(&self) -> bool {
        self.tabs
            .iter()
            .any(|b| b.is_some_and(BackProject::unsaved))
    }

    /// Quit: the first back project with unsaved changes, brought to the front so the quit
    /// dialog can ask about it. Returns whether there was one.
    pub(in crate::app) fn front_next_unsaved(&mut self) -> bool {
        let next = self
            .tabs
            .iter()
            .position(|b| b.is_some_and(BackProject::unsaved));
        match next {
            Some(i) => {
                self.switch_project(i);
                true
            }
            None => false,
        }
    }

    /// The project tabs in the bar, when more than one project is open: each name (`•` when
    /// unsaved) brings it to the front; × closes it.
    pub(in crate::app) fn project_tabs_ui(&mut self, ui: &mut egui::Ui) {
        let front = self.tabs.front();
        let tabs: Vec<(String, bool)> = self
            .tabs
            .iter()
            .map(|b| match b {
                Some(b) => (b.name(), b.unsaved()),
                None => (
                    project_dir::display_name(self.project_path.as_deref()),
                    self.has_unsaved_changes(),
                ),
            })
            .collect();
        let job = self.job_active();
        let mut action = None;
        for (i, (name, unsaved)) in tabs.into_iter().enumerate() {
            let on = i == front;
            let mut label = theme::short_name(&name, 18);
            if unsaved {
                label.push_str(" •");
            }
            let text = if on {
                theme::strong(label)
            } else {
                egui::RichText::new(label).color(theme::DIM)
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let tab = ui
                    .add_enabled(!job || on, egui::Button::selectable(on, text))
                    .on_hover_text(&name)
                    .on_disabled_hover_text(tr().a_render_is_running);
                if tab.clicked() && !on {
                    action = Some((i, false));
                }
                let close = ui
                    .add_enabled(!job, egui::Button::new("✕").frame(false).small())
                    .on_hover_text(tr().close);
                if close.clicked() {
                    action = Some((i, true));
                }
            });
        }
        match action {
            Some((i, false)) => self.switch_project(i),
            Some((i, true)) => self.request_close_project(i),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(tabs: &Tabs<&'static str>) -> Vec<&'static str> {
        tabs.iter().map(|t| t.copied().unwrap_or("*")).collect()
    }

    #[test]
    fn opening_parks_the_front_project_after_it() {
        let mut tabs = Tabs::default();
        assert_eq!((tabs.len(), tabs.front()), (1, 0));
        tabs.open_new("a");
        tabs.open_new("b");
        assert_eq!(names(&tabs), ["a", "b", "*"]);
        assert_eq!(tabs.front(), 2);
        // From the first tab, a new project opens right after it.
        assert_eq!(tabs.switch(0, "c"), "a");
        tabs.open_new("a");
        assert_eq!(names(&tabs), ["a", "*", "b", "c"]);
        assert_eq!(tabs.find(|t| *t == "c"), Some(3));
    }

    #[test]
    fn switching_swaps_the_front_with_a_back_tab() {
        let mut tabs = Tabs::default();
        tabs.open_new("a");
        tabs.open_new("b");
        assert_eq!(tabs.switch(0, "c"), "a");
        assert_eq!(names(&tabs), ["*", "b", "c"]);
        assert_eq!(tabs.switch(2, "a"), "c");
        assert_eq!(names(&tabs), ["a", "b", "*"]);
    }

    #[test]
    fn closing_keeps_the_order_and_picks_a_neighbour() {
        let mut tabs = Tabs::default();
        for t in ["a", "b", "c"] {
            tabs.open_new(t);
        }
        assert_eq!(tabs.switch(1, "d"), "b");
        assert_eq!(names(&tabs), ["a", "*", "c", "d"]);
        assert_eq!(tabs.close_back(0), "a");
        assert_eq!((names(&tabs), tabs.front()), (vec!["*", "c", "d"], 0));
        // The next tab comes to the front, or the one before at the end.
        assert_eq!(tabs.close_front(), Some("c"));
        assert_eq!(names(&tabs), ["*", "d"]);
        tabs.switch(1, "e");
        assert_eq!(tabs.close_front(), Some("e"));
        assert_eq!((names(&tabs), tabs.front()), (vec!["*"], 0));
        assert_eq!(tabs.close_front(), None, "the last project stays");
    }

    fn back(path: Option<&str>, file: ProjectFile, baseline: Option<ProjectFile>) -> BackProject {
        BackProject {
            history: History::new(
                &file.scene,
                &file.timeline,
                file.canvas,
                &file.views,
                &file.variants,
            ),
            file,
            path: path.map(PathBuf::from),
            baseline,
            world_override: None,
            queue: RenderQueue::default(),
            queue_written: None,
            playhead: 0.0,
            camera_override: CameraOverride::default(),
            image: Default::default(),
            video_page: VideoPage::default(),
            notes: Vec::new(),
        }
    }

    /// A back project's `•` and the quit question follow the same rule as the front's.
    #[test]
    fn back_projects_know_their_unsaved_changes() {
        use aktis_scene::timeline::{Interp, Key, Property, Value};
        let saved = ProjectFile::default();
        let mut edited = saved.clone();
        edited.scene.sun.altitude += 5.0;
        let file = "/p/Castle.aktis/project.aktis.toml";
        let path = Some(file);
        assert!(!back(path, saved.clone(), Some(saved.clone())).unsaved());
        assert!(back(path, edited, Some(saved.clone())).unsaved());
        assert_eq!(back(path, saved.clone(), None).name(), "Castle");
        // Untitled: unsaved once it has keys.
        assert!(!back(None, saved.clone(), None).unsaved());
        let mut keyed = saved;
        keyed
            .timeline
            .track_mut(Property::SunAltitude)
            .set_key(Key {
                time: 1.0,
                value: Value::Scalar(20.0),
                interp: Interp::Linear,
                in_handle: None,
                out_handle: None,
            });
        assert!(back(None, keyed, None).unsaved());
        assert!(back(path, ProjectFile::default(), None).is_file(Path::new(file)));
    }

    #[test]
    fn at_most_eight_projects() {
        let mut tabs = Tabs::default();
        for _ in 1..MAX_PROJECTS {
            assert!(!tabs.is_full());
            tabs.open_new("x");
        }
        assert_eq!(tabs.len(), MAX_PROJECTS);
        assert!(tabs.is_full());
    }
}
