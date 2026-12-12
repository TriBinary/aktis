//! Inspector › Props (M17 task 4): players, armor stands and (M20 task 6) mobs placed by
//! hand. A list (add, rename, delete), then the chosen prop's position, yaw and part angles
//! (each with its ◆), skin, stand or mob options and (players and stands) worn and held
//! items. Place drops the prop on the next block clicked in the viewport. See
//! `docs/subsystems/app.md` → "Props".

use crate::strings::{fill, tr};
use aktis_assets::DyeColor;
use aktis_scene::prop::{MAX_PROPS, unique_prop_name, valid_prop_name};
use aktis_scene::{DyeRgb, EquipmentSlot, Prop, PropField, PropKind, PropName, SkinModel};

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
    /// A viewport gizmo drag in progress.
    pub(in crate::app) drag: Option<crate::gizmo::Drag>,
}

/// A kind's label (and a new prop's name).
pub(in crate::app) fn kind_label(k: PropKind) -> &'static str {
    match k {
        PropKind::Player => tr().player,
        PropKind::ArmorStand => tr().armor_stand,
        PropKind::Cow => tr().cow,
        PropKind::Mooshroom => tr().mooshroom,
        PropKind::Pig => tr().pig,
        PropKind::Sheep => tr().sheep,
        PropKind::Chicken => tr().chicken,
        PropKind::Squid => tr().squid,
        PropKind::GlowSquid => tr().glow_squid,
    }
}

/// A slot's label.
fn slot_label(s: EquipmentSlot) -> &'static str {
    match s {
        EquipmentSlot::Head => tr().head,
        EquipmentSlot::Chest => tr().chest,
        EquipmentSlot::Legs => tr().legs,
        EquipmentSlot::Feet => tr().feet,
        EquipmentSlot::Mainhand => tr().main_hand,
        EquipmentSlot::Offhand => tr().off_hand,
    }
}

/// A variant's or dye's label: `light_blue` → "Light blue".
fn pretty(id: &str) -> String {
    let id = id
        .strip_prefix("minecraft:")
        .unwrap_or(id)
        .replace('_', " ");
    let mut c = id.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// Most matches an item picker lists.
const PICKER_ROWS: usize = 60;

/// A searchable item combo box for `value` (an item id, empty = none) from `items`. The
/// search text lives in egui's memory while the list is open. Returns whether the value
/// changed.
fn item_picker(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    value: &mut String,
    items: &[String],
) -> bool {
    let mut changed = false;
    let search_id = ui.make_persistent_id(("item search", &salt));
    let mut search: String = ui.data_mut(|d| d.get_temp(search_id).unwrap_or_default());
    let shown = if value.is_empty() {
        tr().none.to_owned()
    } else {
        value.strip_prefix("minecraft:").unwrap_or(value).to_owned()
    };
    let width = ui.available_width().max(80.0);
    let r = egui::ComboBox::from_id_salt(salt)
        .selected_text(shown)
        .width(width)
        .height(260.0)
        .show_ui(ui, |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut search)
                    .hint_text(tr().search)
                    .desired_width(f32::INFINITY),
            )
            .request_focus();
            if ui.selectable_label(value.is_empty(), tr().none).clicked() {
                value.clear();
                changed = true;
            }
            let needle = search.trim().to_lowercase().replace(' ', "_");
            for id in items
                .iter()
                .filter(|i| needle.is_empty() || i.contains(&needle))
                .take(PICKER_ROWS)
            {
                let label = id.strip_prefix("minecraft:").unwrap_or(id);
                if ui.selectable_label(value == id, label).clicked() {
                    *value = id.clone();
                    changed = true;
                }
            }
        });
    // Closed: the next open starts with an empty search.
    ui.data_mut(|d| {
        if r.inner.is_some() {
            d.insert_temp(search_id, search);
        } else {
            d.remove::<String>(search_id);
        }
    });
    changed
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
        PropField::Position => tr().position,
        PropField::Yaw => tr().yaw,
        PropField::Head => tr().head,
        PropField::Body => tr().body,
        PropField::LeftArm => tr().left_arm,
        PropField::RightArm => tr().right_arm,
        PropField::LeftLeg => tr().left_leg,
        PropField::RightLeg => tr().right_leg,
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

/// The tab. `edit` is the shown scene being edited; `has_world` enables Place; `items`
/// are the loaded world's item ids (empty without a world).
pub(super) fn props_ui(
    ui: &mut egui::Ui,
    edit: &mut Scene,
    state: &mut PropsState,
    keys: &mut Keys<'_>,
    has_world: bool,
    items: &[String],
) -> Vec<PropAction> {
    let mut actions = Vec::new();
    ui.add_space(8.0);
    keys.spacer(ui, |ui| {
        theme::row(ui, tr().add, |ui| {
            let room = edit.props.len() < MAX_PROPS;
            for kind in [PropKind::Player, PropKind::ArmorStand] {
                if ui
                    .add_enabled(room, egui::Button::new(kind_label(kind)))
                    .clicked()
                {
                    actions.push(PropAction::Add(kind));
                }
            }
            ui.add_enabled_ui(room, |ui| {
                ui.menu_button(tr().mob, |ui| {
                    for kind in PropKind::ALL.into_iter().filter(|k| k.is_mob()) {
                        if ui.button(kind_label(kind)).clicked() {
                            actions.push(PropAction::Add(kind));
                            ui.close();
                        }
                    }
                });
            });
        });
    });
    if edit.props.is_empty() {
        ui.add_space(4.0);
        ui.weak(tr().no_props);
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
        theme::row(ui, tr().name, |ui| {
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
                        tr().name_taken
                    } else {
                        tr().not_a_valid_name
                    },
                )
            });
        });
    }

    ui.horizontal(|ui| {
        keys.button(ui, Property::Prop(handle, PropField::Position));
        theme::row(ui, tr().position, |ui| {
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
                .add_enabled(has_world, egui::Button::selectable(on, tr().place))
                .on_hover_text(tr().click_a_block_in_the_viewport_3)
                .clicked()
            {
                state.place = if on { None } else { Some(prop.name.clone()) };
            }
        });
    });
    ui.horizontal(|ui| {
        keys.button(ui, Property::Prop(handle, PropField::Yaw));
        theme::row(ui, tr().yaw, |ui| {
            ui.add(egui::DragValue::new(&mut prop.yaw).speed(0.5).suffix("°"))
        });
    });
    for f in &prop.kind.fields()[2..] {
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
                theme::row(ui, tr().skin, |ui| {
                    let name = std::path::Path::new(&prop.skin)
                        .file_name()
                        .map_or(tr().default.into(), |n| n.to_string_lossy().into_owned());
                    ui.label(name);
                    if ui.button(tr().choose_dots).clicked() {
                        actions.push(PropAction::ChooseSkin(prop.name.clone()));
                    }
                    if !prop.skin.is_empty() && ui.button(tr().default).clicked() {
                        prop.skin.clear();
                        prop.model = SkinModel::Classic;
                    }
                });
            });
            let busy = state.download.is_some();
            keys.spacer(ui, |ui| {
                theme::row(ui, tr().download, |ui| {
                    let w = (ui.available_width() - 30.0).max(60.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut state.player_name)
                            .hint_text(tr().player_name)
                            .desired_width(w),
                    );
                    if busy {
                        ui.spinner();
                    } else if ui
                        .add_enabled(
                            !state.player_name.trim().is_empty(),
                            egui::Button::new(tr().get),
                        )
                        .on_hover_text(tr().download_this_player_s_skin_from)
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
                theme::row(ui, tr().model, |ui| {
                    theme::segmented(
                        ui,
                        &mut prop.model,
                        &[
                            (SkinModel::Classic, tr().classic),
                            (SkinModel::Slim, tr().slim),
                        ],
                    )
                });
            });
        }
        PropKind::ArmorStand => {
            for (label, v) in [
                (tr().arms, &mut prop.arms),
                (tr().base_plate, &mut prop.base_plate),
                (tr().small, &mut prop.small),
            ] {
                keys.spacer(ui, |ui| {
                    theme::row(ui, label, |ui| ui.checkbox(v, ""));
                });
            }
        }
        kind => mob_options(ui, prop, kind, keys),
    }
    if !prop.kind.is_mob() {
        theme::rule(ui);
        theme::section(ui, tr().equipment);
        for slot in EquipmentSlot::ALL {
            keys.spacer(ui, |ui| {
                theme::row(ui, slot_label(slot), |ui| {
                    let name = prop.name.clone();
                    let value = prop.equipment.item_mut(slot);
                    if items.is_empty() {
                        // No world: the id can still be typed.
                        ui.add(egui::TextEdit::singleline(value).hint_text(tr().item_id));
                    } else {
                        item_picker(ui, ("prop item", name, slot), value, items);
                    }
                });
            });
            let leather = prop.equipment.item(slot).contains("leather_");
            if let (true, Some(dye)) = (leather, prop.equipment.dye_mut(slot)) {
                keys.spacer(ui, |ui| {
                    theme::row(ui, "", |ui| {
                        let mut on = dye.is_some();
                        if ui.checkbox(&mut on, tr().dye).changed() {
                            *dye = on.then_some(DyeRgb([0xA0, 0x65, 0x40]));
                        }
                        if let Some(d) = dye {
                            ui.color_edit_button_srgb(&mut d.0);
                        }
                    });
                });
            }
        }
    }
    theme::rule(ui);
    keys.spacer(ui, |ui| {
        theme::row(ui, "", |ui| {
            if ui.button(tr().delete).clicked() {
                actions.push(PropAction::Delete(prop.name.clone()));
            }
        });
    });
    actions
}

/// A mob's options: variant, wool colour and sheared (sheep), baby.
fn mob_options(ui: &mut egui::Ui, prop: &mut Prop, kind: PropKind, keys: &mut Keys<'_>) {
    let variants = kind.variants();
    if !variants.is_empty() {
        keys.spacer(ui, |ui| {
            theme::row(ui, tr().variant_2, |ui| {
                let mut v = variants
                    .iter()
                    .position(|v| *v == prop.variant)
                    .unwrap_or(0);
                let labels: Vec<String> = variants.iter().map(|v| pretty(v)).collect();
                let options: Vec<(usize, &str)> = labels
                    .iter()
                    .enumerate()
                    .map(|(i, l)| (i, l.as_str()))
                    .collect();
                if theme::segmented(ui, &mut v, &options) {
                    prop.variant = variants[v].to_owned();
                }
            });
        });
    }
    if kind == PropKind::Sheep {
        keys.spacer(ui, |ui| {
            theme::row(ui, tr().wool, |ui| {
                let current = DyeColor::from_name(&prop.color).unwrap_or(DyeColor::White);
                egui::ComboBox::from_id_salt(("prop wool", &prop.name))
                    .selected_text(pretty(current.name()))
                    .show_ui(ui, |ui| {
                        for c in DyeColor::ALL {
                            if ui
                                .selectable_label(c == current, pretty(c.name()))
                                .clicked()
                            {
                                prop.color = if c == DyeColor::White {
                                    String::new()
                                } else {
                                    c.name().to_owned()
                                };
                            }
                        }
                    });
            });
        });
        keys.spacer(ui, |ui| {
            theme::row(ui, tr().sheared, |ui| ui.checkbox(&mut prop.sheared, ""));
        });
    }
    keys.spacer(ui, |ui| {
        theme::row(ui, tr().baby, |ui| ui.checkbox(&mut prop.baby, ""));
    });
}

impl AktisApp {
    /// Applies the Props tab's actions to the base scene and the timeline.
    pub(super) fn apply_prop_actions(&mut self, actions: Vec<PropAction>) {
        for a in actions {
            match a {
                PropAction::Add(kind) => {
                    let base = kind_label(kind);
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
            .set_title(tr().player_skin)
            .add_filter(tr().png_image, &["png"])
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
            Err(e) => self.project_notes = vec![(true, fill(tr().skin_2, &[("e", &e)]))],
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
