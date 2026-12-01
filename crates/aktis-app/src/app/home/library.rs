//! Home › Minecraft: the library shared by every project (ADR 0022): install folders found
//! or added by hand, and per instance the resource and shader packs added from outside its
//! own `resourcepacks/` and `shaderpacks/`. Choosing a world and enabling packs stay in the
//! workspace's Project panel until the World panel replaces it.

use super::*;
use crate::project::instance_label;

impl AktisApp {
    pub(super) fn library_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Minecraft");
        ui.label(
            "Installs found on this computer and folders you added. Every project picks its \
             world and packs from these.",
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui
                .button("Add folder…")
                .on_hover_text("A vanilla .minecraft folder, a Prism Launcher data folder or one Prism instance")
                .clicked()
                && let Some(dir) = rfd::FileDialog::new()
                    .set_title("Add a Minecraft folder")
                    .pick_folder()
            {
                self.project.add_folder(dir);
            }
            if ui.button("Rescan").clicked() {
                self.project.rescan();
                self.shader_packs_found = None;
            }
        });
        if let Some(message) = self.project.message() {
            ui.colored_label(ui.visuals().warn_fg_color, message);
        }

        let extra = self.project.settings.extra_dirs.clone();
        if !extra.is_empty() {
            ui.add_space(8.0);
            ui.strong("Added folders");
            for dir in &extra {
                ui.horizontal(|ui| {
                    if ui
                        .small_button("Remove")
                        .on_hover_text("Forget this folder (nothing on disk changes)")
                        .clicked()
                    {
                        self.project.remove_folder(dir);
                        self.shader_packs_found = None;
                    }
                    ui.label(dir.display().to_string());
                });
            }
        }

        ui.add_space(8.0);
        ui.strong("Instances");
        let instances = self.project.instances().to_vec();
        if instances.is_empty() {
            ui.weak("No Minecraft installs found. Add a folder.");
        }
        let mut forget_pack = None;
        let mut forget_shader = None;
        for i in &instances {
            egui::CollapsingHeader::new(instance_label(i))
                .id_salt(("library_instance", &i.game_dir))
                .show(ui, |ui| {
                    ui.weak(i.game_dir.display().to_string());
                    if i.has_client_jar() {
                        ui.weak(format!("Client jar: {}", i.client_jar.display()));
                    } else {
                        ui.colored_label(
                            ui.visuals().warn_fg_color,
                            "No client jar yet: launch this version once in Minecraft.",
                        );
                    }
                    let added = self
                        .project
                        .settings
                        .packs
                        .get(&i.game_dir)
                        .map(|c| c.added.clone())
                        .unwrap_or_default();
                    pack_list(ui, "Resource packs added", &added, |pack| {
                        forget_pack = Some((i.game_dir.clone(), pack.to_owned()));
                    });
                    let shaders = self
                        .shader_pack_choices
                        .get(&i.game_dir)
                        .map(|c| c.added.clone())
                        .unwrap_or_default();
                    pack_list(ui, "Shader packs added", &shaders, |pack| {
                        forget_shader = Some((i.game_dir.clone(), pack.to_owned()));
                    });
                    ui.weak(
                        "Packs in the instance's own resourcepacks/ and shaderpacks/ folders are \
                         always offered.",
                    );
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
    ui.add_space(4.0);
    ui.label(heading);
    for pack in packs {
        ui.horizontal(|ui| {
            if ui
                .small_button("Forget")
                .on_hover_text("Remove from the list (the pack stays on disk)")
                .clicked()
            {
                forget(pack);
            }
            let missing = !pack.exists();
            let text = pack.display().to_string();
            if missing {
                ui.colored_label(ui.visuals().warn_fg_color, format!("{text} (missing)"));
            } else {
                ui.label(text);
            }
        });
    }
}
