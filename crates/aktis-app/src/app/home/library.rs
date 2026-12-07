//! Home › Minecraft: the library shared by every project (ADR 0022): install folders found
//! or added by hand, per instance the resource and shader packs added from outside its own
//! `resourcepacks/` and `shaderpacks/`, and whether player-head skins are downloaded (M16).
//! Choosing a world and enabling packs stay in the workspace's Project panel until the World
//! panel replaces it.

use super::*;
use crate::project::instance_label;
use crate::strings::{fill, tr};

impl AktisApp {
    pub(super) fn library_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui
                .button(tr().add_folder)
                .on_hover_text(tr().a_launcher_folder_or_one_instance)
                .clicked()
                && let Some(dir) = rfd::FileDialog::new()
                    .set_title(tr().add_a_minecraft_folder)
                    .pick_folder()
            {
                self.project.add_folder(dir);
            }
            if ui.button(tr().rescan).clicked() {
                self.project.rescan();
                self.shader_packs_found = None;
            }
        });
        if let Some(message) = self.project.message() {
            theme::warn(ui, message);
        }

        let extra = self.project.settings.extra_dirs.clone();
        if !extra.is_empty() {
            theme::section(ui, tr().folders);
            for dir in &extra {
                ui.horizontal(|ui| {
                    ui.label(dir.display().to_string());
                    if ui.small_button(tr().remove).clicked() {
                        self.project.remove_folder(dir);
                        self.shader_packs_found = None;
                    }
                });
            }
        }

        theme::section(ui, tr().skins);
        let mut download = crate::skins::downloads();
        if ui
            .checkbox(&mut download, tr().download)
            .on_hover_text(tr().fetch_player_head_skins_from_mojang)
            .changed()
        {
            crate::skins::set_downloads(download);
        }

        theme::section(ui, tr().instances);
        let instances = self.project.instances().to_vec();
        if instances.is_empty() {
            ui.weak(tr().none_found);
        }
        let mut forget_pack = None;
        let mut forget_shader = None;
        for i in &instances {
            egui::CollapsingHeader::new(instance_label(i))
                .id_salt(("library_instance", &i.game_dir))
                .show(ui, |ui| {
                    ui.weak(i.game_dir.display().to_string());
                    if !i.has_client_jar() {
                        theme::warn(ui, tr().no_client_jar_launch_this_version);
                    }
                    let added = self
                        .project
                        .settings
                        .packs
                        .get(&i.game_dir)
                        .map(|c| c.added.clone())
                        .unwrap_or_default();
                    pack_list(ui, tr().resource_packs, &added, |pack| {
                        forget_pack = Some((i.game_dir.clone(), pack.to_owned()));
                    });
                    let shaders = self
                        .shader_pack_choices
                        .get(&i.game_dir)
                        .map(|c| c.added.clone())
                        .unwrap_or_default();
                    pack_list(ui, tr().shader_packs, &shaders, |pack| {
                        forget_shader = Some((i.game_dir.clone(), pack.to_owned()));
                    });
                });
        }
        if let Some((game, pack)) = forget_pack {
            self.project.forget_pack(&game, &pack);
        }
        if let Some((game, pack)) = forget_shader
            && let Some(choice) = self.shader_pack_choices.get_mut(&game)
        {
            choice.added.retain(|p| *p != pack);
            if choice.selected.as_ref() == Some(&pack) {
                choice.selected = None;
            }
            self.shader_packs_found = None;
        }
    }
}

/// A heading and one row per pack with Forget; nothing when `packs` is empty.
fn pack_list(ui: &mut egui::Ui, heading: &str, packs: &[PathBuf], mut forget: impl FnMut(&Path)) {
    if packs.is_empty() {
        return;
    }
    theme::section(ui, heading);
    for pack in packs {
        ui.horizontal(|ui| {
            let text = pack.display().to_string();
            if pack.exists() {
                ui.label(text);
            } else {
                theme::warn(ui, fill(tr().text_missing, &[("text", &text)]));
            }
            if ui.small_button(tr().forget).clicked() {
                forget(pack);
            }
        });
    }
}
