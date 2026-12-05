//! Inspector › Props (M17 task 4): players and armor stands placed by hand. A list (add,
//! rename, delete), then the chosen prop's position, yaw and part angles (each with its ◆),
//! skin and stand options. Place drops the prop on the next block clicked in the viewport.
//! See `docs/subsystems/app.md` → "Props".

use aktis_scene::prop::{MAX_PROPS, unique_prop_name, valid_prop_name};
use aktis_scene::{Prop, PropField, PropKind, PropName, SkinModel};

use super::*;

/// The Props tab's own state (not saved).
#[derive(Default)]
pub(in crate::app) struct PropsState {
    /// The chosen prop's name.
    pub(in crate::app) selected: Option<String>,
    /// The Name field while it is edited, and the prop it belongs to.
    rename: Option<(String, String)>,
    /// The Download field.
    player_name: String,
    /// A running skin download: the prop it is for and the download.
    pub(in crate::app) download: Option<(String, crate::skins::SkinDownload)>,
    /// Place is on for this prop: the next click in the viewport moves it there.
    pub(in crate::app) place: Option<String>,
}

/// What the tab asks for beyond field edits (applied after the edit is routed).
pub(super) enum PropAction {
    /// Add a prop of this kind.
    Add(PropKind),
    /// Delete the prop and its tracks.
    Delete(String),
    /// Rename the prop and its tracks: (old, new).
    Rename(String, String),
    /// Pick a skin file for the prop.
    ChooseSkin(String),
    /// Download a skin by player name for the prop: (prop, player).
    Download(String, String),
}

/// A part's label.
fn field_label(f: PropField) -> &'static str {
    match f {
        PropField::Position => "Position",
        PropField::Yaw => "Yaw",
        PropField::Head => "Head",
        PropField::Body => "Body",
        PropField::LeftArm => "Left arm",
        PropField::RightArm => "Right arm",
        PropField::LeftLeg => "Left leg",
        PropField::RightLeg => "Right leg",
    }
}

/// Three drag boxes for `v`.
fn vec3_drags(ui: &mut egui::Ui, v: &mut glam::Vec3, speed: f64, suffix: &str) {
    ui.spacing_mut().item_spacing.x = 2.0;
    let w = ((ui.available_width() - 4.0) / 3.0).max(36.0);
    for c in [&mut v.x, &mut v.y, &mut v.z] {
        ui.add_sized(
            [w, ui.spacing().interact_size.y],
            egui::DragValue::new(c)
                .speed(speed)
                .suffix(suffix)
                .max_decimals(2),
        );
    }
}

/// The tab. `edit` is the shown scene being edited; `has_world` enables Place;
/// `downloading` is a skin download running.
pub(super) fn props_ui(
    ui: &mut egui::Ui,
    edit: &mut Scene,
    state: &mut PropsState,
    keys: &mut Keys<'_>,
    has_world: bool,
) -> Vec<PropAction> {
    let mut actions = Vec::new();
    ui.add_space(8.0);
    keys.spacer(ui, |ui| {
        theme::row(ui, "Add", |ui| {
            let room = edit.props.len() < MAX_PROPS;
            if ui.add_enabled(room, egui::Button::new("Player")).clicked() {
                actions.push(PropAction::Add(PropKind::Player));
            }
            if ui
                .add_enabled(room, egui::Button::new("Armor stand"))
                .clicked()
            {
                actions.push(PropAction::Add(PropKind::ArmorStand));
            }
        });
    });
    if edit.props.is_empty() {
        ui.add_space(4.0);
        ui.weak("No props.");
        return actions;
    }
    ui.add_space(4.0);
    for p in &edit.props {
        let on = state.selected.as_deref() == Some(p.name.as_str());
        if ui.selectable_label(on, p.name.as_str()).clicked() {
            state.selected = Some(p.name.clone());
        }
    }
    let Some(i) = state
        .selected
        .as_ref()
        .and_then(|n| edit.props.iter().position(|p| &p.name == n))
    else {
        return actions;
    };
    let names: Vec<String> = edit.props.iter().map(|p| p.name.clone()).collect();
    let prop = &mut edit.props[i];
    let handle = PropName::new(&prop.name);
    theme::rule(ui);

    // Name: committed when the field loses focus, if it is valid and free.
    if state.rename.as_ref().is_none_or(|(of, _)| of != &prop.name) {
        state.rename = Some((prop.name.clone(), prop.name.clone()));
    }
    let (_, text) = state.rename.as_mut().expect("just set");
    let taken = *text != prop.name && names.contains(text);
    let ok = valid_prop_name(text) && !taken;
    keys.spacer(ui, |ui| {
        theme::row(ui, "Name", |ui| {
            let r = ui.text_edit_singleline(text);
            if r.lost_focus() {
                if ok && *text != prop.name {
                    actions.push(PropAction::Rename(prop.name.clone(), text.clone()));
                } else {
                    *text = prop.name.clone();
                }
            }
        });
    });
    if !ok {
        keys.spacer(ui, |ui| {
            theme::row(ui, "", |ui| {
                theme::warn(
                    ui,
                    if taken {
                        "Name taken"
                    } else {
                        "Not a valid name"
                    },
                )
            });
        });
    }

    ui.horizontal(|ui| {
        keys.button(ui, Property::Prop(handle, PropField::Position));
        theme::row(ui, "Position", |ui| {
            vec3_drags(ui, &mut prop.position, 0.05, "")
        });
    });
    if !has_world && state.place.is_some() {
        state.place = None;
    }
    keys.spacer(ui, |ui| {
        theme::row(ui, "", |ui| {
            let on = state.place.as_deref() == Some(prop.name.as_str());
            if ui
                .add_enabled(has_world, egui::Button::selectable(on, "Place"))
                .on_hover_text("Click a block in the viewport to stand it there")
                .clicked()
            {
                state.place = if on { None } else { Some(prop.name.clone()) };
            }
        });
    });
    ui.horizontal(|ui| {
        keys.button(ui, Property::Prop(handle, PropField::Yaw));
        theme::row(ui, "Yaw", |ui| {
            ui.add(egui::DragValue::new(&mut prop.yaw).speed(0.5).suffix("°"))
        });
    });
    for f in &PropField::ALL[2..] {
        let v = f.vec3_mut(prop).expect("parts are vectors");
        ui.horizontal(|ui| {
            keys.button(ui, Property::Prop(handle, *f));
            theme::row(ui, field_label(*f), |ui| vec3_drags(ui, v, 0.5, "°"));
        });
    }

    theme::rule(ui);
    match prop.kind {
        PropKind::Player => {
            keys.spacer(ui, |ui| {
                theme::row(ui, "Skin", |ui| {
                    let name = std::path::Path::new(&prop.skin)
                        .file_name()
                        .map_or("Default".into(), |n| n.to_string_lossy().into_owned());
                    ui.label(name);
                    if ui.button("Choose…").clicked() {
                        actions.push(PropAction::ChooseSkin(prop.name.clone()));
                    }
                    if !prop.skin.is_empty() && ui.button("Default").clicked() {
                        prop.skin.clear();
                        prop.model = SkinModel::Classic;
                    }
                });
            });
            let busy = state.download.is_some();
            keys.spacer(ui, |ui| {
                theme::row(ui, "Download", |ui| {
                    let w = (ui.available_width() - 30.0).max(60.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut state.player_name)
                            .hint_text("Player name")
                            .desired_width(w),
                    );
                    if busy {
                        ui.spinner();
                    } else if ui
                        .add_enabled(
                            !state.player_name.trim().is_empty(),
                            egui::Button::new("Get"),
                        )
                        .on_hover_text("Download this player's skin from Mojang")
                        .clicked()
                    {
                        actions.push(PropAction::Download(
                            prop.name.clone(),
                            state.player_name.trim().to_owned(),
                        ));
                    }
                });
            });
            keys.spacer(ui, |ui| {
                theme::row(ui, "Model", |ui| {
                    theme::segmented(
                        ui,
                        &mut prop.model,
                        &[(SkinModel::Classic, "Classic"), (SkinModel::Slim, "Slim")],
                    )
                });
            });
        }
        PropKind::ArmorStand => {
            for (label, v) in [
                ("Arms", &mut prop.arms),
                ("Base plate", &mut prop.base_plate),
                ("Small", &mut prop.small),
            ] {
                keys.spacer(ui, |ui| {
                    theme::row(ui, label, |ui| ui.checkbox(v, ""));
                });
            }
        }
    }
    theme::rule(ui);
    keys.spacer(ui, |ui| {
        theme::row(ui, "", |ui| {
            if ui.button("Delete").clicked() {
                actions.push(PropAction::Delete(prop.name.clone()));
            }
        });
    });
    actions
}

impl AktisApp {
    /// Applies the Props tab's actions to the base scene and the timeline.
    pub(super) fn apply_prop_actions(&mut self, actions: Vec<PropAction>) {
        for a in actions {
            match a {
                PropAction::Add(kind) => {
                    let base = match kind {
                        PropKind::Player => "Player",
                        PropKind::ArmorStand => "Armor stand",
                    };
                    let name = unique_prop_name(&self.scene.props, base);
                    let at = self.new_prop_position();
                    let mut prop = Prop::new(kind, &name, at);
                    // Facing the camera.
                    prop.yaw = (self.shown_scene().camera.yaw + 180.0).rem_euclid(360.0);
                    self.scene.props.push(prop);
                    self.props_state.selected = Some(name);
                }
                PropAction::Delete(name) => {
                    self.scene.props.retain(|p| p.name != name);
                    self.timeline.remove_prop(&name);
                    self.props_state.selected = None;
                    self.props_state.place = None;
                }
                PropAction::Rename(old, new) => {
                    if let Some(p) = self.scene.props.iter_mut().find(|p| p.name == old) {
                        p.name = new.clone();
                        self.timeline.rename_prop(&old, &new);
                        self.props_state.selected = Some(new);
                        self.props_state.place = None;
                    }
                }
                PropAction::ChooseSkin(name) => self.choose_prop_skin(&name),
                PropAction::Download(name, player) => {
                    if self.project_root().is_none() && !self.save_project() {
                        continue;
                    }
                    let ctx = self.egui_ctx.clone();
                    let download =
                        crate::skins::SkinDownload::spawn(&player, move || ctx.request_repaint());
                    self.props_state.download = Some((name, download));
                }
            }
        }
    }

    /// Where a new prop stands: on the block in the middle of the view, else 4 blocks in
    /// front of the camera.
    fn new_prop_position(&self) -> glam::Vec3 {
        let camera = self.shown_scene().camera;
        let picked = self.session.world.as_ref().and_then(|w| {
            crate::focus::pick_place(&w.blocks.grid, &camera, (2, 2), glam::Vec2::ONE)
        });
        picked.unwrap_or_else(|| {
            let (forward, _, _) = camera.basis();
            camera.position + forward * 4.0
        })
    }

    /// Skin › Choose…: copies a PNG into the project's `skins/` folder (saving an untitled
    /// project first) and gives it to the prop, guessing Classic or Slim from its arms.
    fn choose_prop_skin(&mut self, name: &str) {
        let Some(picked) = rfd::FileDialog::new()
            .set_title("Player skin")
            .add_filter("PNG image", &["png"])
            .pick_file()
        else {
            return;
        };
        if self.project_root().is_none() && !self.save_project() {
            return;
        }
        let Some(root) = self.project_root() else {
            return;
        };
        let stem = picked
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let result = std::fs::read(&picked)
            .map_err(|e| format!("can't read {}: {e}", picked.display()))
            .and_then(|bytes| crate::skins::import_prop_skin(&root, &stem, &bytes));
        self.set_prop_skin(name, result);
    }

    /// Gives prop `name` the imported skin (`(path, slim)`), or notes the error.
    fn set_prop_skin(&mut self, name: &str, result: Result<(String, bool), String>) {
        match result {
            Ok((rel, slim)) => {
                if let Some(p) = self.scene.props.iter_mut().find(|p| p.name == name) {
                    p.skin = rel;
                    p.model = if slim {
                        SkinModel::Slim
                    } else {
                        SkinModel::Classic
                    };
                }
            }
            Err(e) => self.project_notes = vec![(true, format!("Skin: {e}"))],
        }
    }

    /// Picks up a finished skin download: copies it into the project's `skins/` folder and
    /// gives it to its prop.
    pub(in crate::app) fn sync_prop_download(&mut self) {
        let Some((_, download)) = &self.props_state.download else {
            return;
        };
        let Some(result) = download.poll() else {
            return;
        };
        let (name, download) = self.props_state.download.take().expect("checked");
        let result = result.and_then(|(bytes, slim)| {
            let root = self
                .project_root()
                .ok_or_else(|| "the project has no folder".to_owned())?;
            let (rel, _) = crate::skins::import_prop_skin(&root, &download.name, &bytes)?;
            Ok((rel, slim))
        });
        self.set_prop_skin(&name, result);
    }
}
