//! Undo/redo for the base scene and the timeline (M7 task 5c). Behaviour:
//! `docs/subsystems/app.md` → "Undo and redo".
//!
//! The app shows the history the current state once per frame ([`History::observe`]). A
//! change becomes one step when the state is *settled* (no mouse button held, no text field
//! being typed in), so a drag or a slider pull is one step however many frames it lasts.
//! Changes that aren't edits (fly-camera movement) are taken in without a step
//! ([`History::absorb_camera`]).

use std::collections::VecDeque;

use aktis_scene::timeline::Timeline;
use aktis_scene::{Camera, Scene};

/// Most steps kept; the oldest is dropped past this.
pub const LIMIT: usize = 100;

/// What one step restores.
#[derive(Debug, Clone, PartialEq)]
struct Snapshot {
    scene: Scene,
    timeline: Timeline,
}

/// Undo and redo stacks plus the last recorded state.
#[derive(Debug, Clone)]
pub struct History {
    /// States to go back to, oldest first.
    undo: VecDeque<Snapshot>,
    /// States undone, most recent last.
    redo: Vec<Snapshot>,
    /// The state as last recorded; a different current state is an edit in progress.
    recorded: Snapshot,
}

impl History {
    /// An empty history starting at this state.
    pub fn new(scene: &Scene, timeline: &Timeline) -> Self {
        Self {
            undo: VecDeque::new(),
            redo: Vec::new(),
            recorded: Snapshot {
                scene: scene.clone(),
                timeline: timeline.clone(),
            },
        }
    }

    /// Forgets every step (New, Open) and starts at this state.
    pub fn reset(&mut self, scene: &Scene, timeline: &Timeline) {
        *self = Self::new(scene, timeline);
    }

    /// Called once per frame: when `settled` and the state differs from the recorded one,
    /// the recorded state becomes an undo step and redo is cleared.
    pub fn observe(&mut self, scene: &Scene, timeline: &Timeline, settled: bool) {
        if settled && !self.is_recorded(scene, timeline) {
            let before = std::mem::replace(
                &mut self.recorded,
                Snapshot {
                    scene: scene.clone(),
                    timeline: timeline.clone(),
                },
            );
            self.undo.push_back(before);
            while self.undo.len() > LIMIT {
                self.undo.pop_front();
            }
            self.redo.clear();
        }
    }

    /// Takes the fly camera's moves of the base camera (position, yaw, pitch) into the
    /// recorded state, so they never become a step.
    pub fn absorb_camera(&mut self, camera: &Camera) {
        let recorded = &mut self.recorded.scene.camera;
        recorded.position = camera.position;
        recorded.yaw = camera.yaw;
        recorded.pitch = camera.pitch;
    }

    /// Whether Undo would do something (a step, or an edit not yet recorded).
    pub fn can_undo(&self, scene: &Scene, timeline: &Timeline) -> bool {
        !self.undo.is_empty() || !self.is_recorded(scene, timeline)
    }

    /// Whether Redo would do something.
    pub fn can_redo(&self, scene: &Scene, timeline: &Timeline) -> bool {
        !self.redo.is_empty() && self.is_recorded(scene, timeline)
    }

    /// Goes back one step: an edit not yet recorded is recorded first, so it is the one
    /// undone. Returns whether anything changed.
    pub fn undo(&mut self, scene: &mut Scene, timeline: &mut Timeline) -> bool {
        self.observe(scene, timeline, true);
        let Some(before) = self.undo.pop_back() else {
            return false;
        };
        let now = std::mem::replace(&mut self.recorded, before);
        self.redo.push(now);
        self.restore(scene, timeline);
        true
    }

    /// Goes forward one step. Does nothing after a new edit (which clears redo). Returns
    /// whether anything changed.
    pub fn redo(&mut self, scene: &mut Scene, timeline: &mut Timeline) -> bool {
        self.observe(scene, timeline, true);
        let Some(after) = self.redo.pop() else {
            return false;
        };
        let now = std::mem::replace(&mut self.recorded, after);
        self.undo.push_back(now);
        self.restore(scene, timeline);
        true
    }

    /// Number of undo steps kept.
    #[cfg(test)]
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    fn is_recorded(&self, scene: &Scene, timeline: &Timeline) -> bool {
        self.recorded.scene == *scene && self.recorded.timeline == *timeline
    }

    fn restore(&self, scene: &mut Scene, timeline: &mut Timeline) {
        *scene = self.recorded.scene.clone();
        *timeline = self.recorded.timeline.clone();
    }
}

#[cfg(test)]
mod tests;
