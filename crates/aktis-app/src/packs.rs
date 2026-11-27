//! Resource Packs section of the project panel: which packs are enabled for an instance, in
//! which order, and the pack details shown next to them. See `docs/subsystems/app.md` →
//! "Resource packs".

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use aktis_assets::{AssetStack, Compatibility, GameInstance, PackFormat, PackMeta};
use serde::{Deserialize, Serialize};

/// One instance's pack choices (saved).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PackChoice {
    /// Enabled packs, **highest priority first** (the top of the list wins, as in the game).
    pub enabled: Vec<PathBuf>,
    /// Packs added with "Add pack…" from outside the instance's `resourcepacks/`.
    pub added: Vec<PathBuf>,
}

impl PackChoice {
    /// Enabled packs in stacking order, **lowest priority first** (for `LoadRequest::packs`).
    pub fn stack_order(&self) -> Vec<PathBuf> {
        self.enabled.iter().rev().cloned().collect()
    }

    /// Packs that can be enabled: `found` (the instance's `resourcepacks/`) plus added ones,
    /// without the enabled ones, sorted by name, no duplicates.
    pub fn available(&self, found: &[PathBuf]) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = found
            .iter()
            .chain(&self.added)
            .filter(|p| !self.enabled.contains(p))
            .cloned()
            .collect();
        out.sort_by_key(|p| (pack_name(p).to_lowercase(), p.clone()));
        out.dedup();
        out
    }

    /// Puts `pack` on top of the enabled list.
    pub fn enable(&mut self, pack: &Path) {
        self.enabled.retain(|p| p != pack);
        self.enabled.insert(0, pack.to_path_buf());
    }

    /// Removes `pack` from the enabled list.
    pub fn disable(&mut self, pack: &Path) {
        self.enabled.retain(|p| p != pack);
    }

    /// Moves enabled pack `index` one place up (towards higher priority).
    pub fn move_up(&mut self, index: usize) {
        if index > 0 && index < self.enabled.len() {
            self.enabled.swap(index, index - 1);
        }
    }

    /// Moves enabled pack `index` one place down (towards lower priority).
    pub fn move_down(&mut self, index: usize) {
        if index + 1 < self.enabled.len() {
            self.enabled.swap(index, index + 1);
        }
    }

    /// Remembers a pack from outside `resourcepacks/` and enables it on top.
    pub fn add(&mut self, pack: PathBuf) {
        if !self.added.contains(&pack) {
            self.added.push(pack.clone());
        }
        self.enable(&pack);
    }

    /// Forgets an added pack (and disables it).
    pub fn forget(&mut self, pack: &Path) {
        self.added.retain(|p| p != pack);
        self.disable(pack);
    }
}

/// Details shown for a pack.
#[derive(Debug, Clone, PartialEq)]
pub struct PackInfo {
    /// `pack.mcmeta` description, or the reason it couldn't be read.
    pub description: String,
    /// Whether the pack's declared formats match the game's.
    pub compatibility: Compatibility,
    /// The pack is missing or can't be opened (it will be left out when loading).
    pub broken: bool,
}

impl PackInfo {
    fn read(path: &Path, game: Option<PackFormat>) -> Self {
        match PackMeta::read(path) {
            Ok(Some(meta)) => Self {
                compatibility: meta.compatibility(game),
                description: meta.description,
                broken: false,
            },
            Ok(None) => Self {
                description: "No pack.mcmeta".to_owned(),
                compatibility: Compatibility::Unknown,
                broken: false,
            },
            Err(e) => Self {
                description: if path.exists() {
                    e.to_string()
                } else {
                    "Missing".to_owned()
                },
                compatibility: Compatibility::Unknown,
                broken: true,
            },
        }
    }

    /// Hover text: description plus any format warning.
    fn hover(&self, path: &Path) -> String {
        let mut s = format!("{}\n{}", self.description, path.display());
        match self.compatibility {
            Compatibility::TooOld => s.push_str("\nMade for an older game version"),
            Compatibility::TooNew => s.push_str("\nMade for a newer game version"),
            _ => {}
        }
        s
    }

    fn warning(&self) -> bool {
        self.broken
            || matches!(
                self.compatibility,
                Compatibility::TooOld | Compatibility::TooNew
            )
    }
}

/// A change clicked this frame, applied after drawing the lists.
enum Op {
    Up(usize),
    Down(usize),
    Enable(PathBuf),
    Disable(PathBuf),
    Add(PathBuf),
    Forget(PathBuf),
}

/// Cached pack details for the chosen instance.
#[derive(Default)]
pub struct PacksCache {
    /// Game folder the cache belongs to.
    instance: Option<PathBuf>,
    /// The instance's `resourcepacks/` contents.
    found: Vec<PathBuf>,
    /// The client jar's pack format.
    game: Option<PackFormat>,
    info: HashMap<PathBuf, PackInfo>,
}

impl PacksCache {
    /// Forgets everything (next draw rescans `resourcepacks/` and re-reads `pack.mcmeta`s).
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    fn refresh(&mut self, instance: &GameInstance) {
        if self.instance.as_ref() == Some(&instance.game_dir) {
            return;
        }
        self.clear();
        self.instance = Some(instance.game_dir.clone());
        self.found = match instance.resource_packs() {
            Ok(packs) => packs.into_iter().map(|p| p.path).collect(),
            Err(e) => {
                log::warn!("{}: {e}", instance.game_dir.display());
                Vec::new()
            }
        };
        self.game = AssetStack::open(&instance.client_jar, &[])
            .ok()
            .and_then(|(s, _)| s.game_pack_format());
    }

    fn info(&mut self, path: &Path) -> &PackInfo {
        let game = self.game;
        self.info
            .entry(path.to_path_buf())
            .or_insert_with(|| PackInfo::read(path, game))
    }
}

/// Draws the Resource Packs section for `instance`. `applied` is the stack order the shown
/// world was loaded with, if it came from the panel with this instance (Apply is offered when
/// the choice differs); `can_apply` is false while a load runs. Returns true when Apply was
/// clicked. Changes to `choice` are saved with the rest of the app state.
pub fn ui(
    ui: &mut egui::Ui,
    instance: &GameInstance,
    choice: &mut PackChoice,
    cache: &mut PacksCache,
    applied: Option<&[PathBuf]>,
    can_apply: bool,
) -> bool {
    cache.refresh(instance);
    let mut apply = false;
    let warn = ui.visuals().warn_fg_color;

    ui.label("Enabled (top wins)");
    if choice.enabled.is_empty() {
        ui.weak("None: vanilla textures");
    }
    let mut op: Option<Op> = None;
    let count = choice.enabled.len();
    for (i, path) in choice.enabled.iter().enumerate() {
        let info = cache.info(path).clone();
        ui.horizontal(|ui| {
            if ui
                .add_enabled(i > 0, egui::Button::new("⏶").small())
                .on_hover_text("Higher priority")
                .clicked()
            {
                op = Some(Op::Up(i));
            }
            if ui
                .add_enabled(i + 1 < count, egui::Button::new("⏷").small())
                .on_hover_text("Lower priority")
                .clicked()
            {
                op = Some(Op::Down(i));
            }
            if ui.small_button("−").on_hover_text("Disable").clicked() {
                op = Some(Op::Disable(path.clone()));
            }
            pack_label(ui, path, &info, warn);
        });
    }

    ui.add_space(4.0);
    ui.label("Available");
    let available = choice.available(&cache.found);
    if available.is_empty() {
        ui.weak("No other packs in resourcepacks/");
    }
    for path in &available {
        let info = cache.info(path).clone();
        ui.horizontal(|ui| {
            if ui
                .small_button("+")
                .on_hover_text("Enable on top")
                .clicked()
            {
                op = Some(Op::Enable(path.clone()));
            }
            if choice.added.contains(path)
                && ui
                    .small_button("✕")
                    .on_hover_text("Forget this added pack")
                    .clicked()
            {
                op = Some(Op::Forget(path.clone()));
            }
            pack_label(ui, path, &info, warn);
        });
    }

    ui.horizontal(|ui| {
        ui.menu_button("Add pack…", |ui| {
            let picked = if ui.button("Zip file…").clicked() {
                rfd::FileDialog::new()
                    .set_title("Choose a resource pack")
                    .add_filter("Resource pack", &["zip"])
                    .pick_file()
            } else if ui.button("Folder…").clicked() {
                rfd::FileDialog::new()
                    .set_title("Choose an unpacked resource pack folder")
                    .pick_folder()
            } else {
                None
            };
            if let Some(p) = picked {
                op = Some(Op::Add(p));
                ui.close();
            }
        });
        if ui
            .button("Rescan")
            .on_hover_text("Re-read resourcepacks/ and pack details")
            .clicked()
        {
            cache.clear();
        }
    });

    if let Some(op) = op {
        match op {
            Op::Up(i) => choice.move_up(i),
            Op::Down(i) => choice.move_down(i),
            Op::Enable(p) => choice.enable(&p),
            Op::Disable(p) => choice.disable(&p),
            Op::Add(p) => choice.add(p),
            Op::Forget(p) => choice.forget(&p),
        }
    }

    if let Some(applied) = applied {
        let pending = applied != choice.stack_order().as_slice();
        if ui
            .add_enabled(pending && can_apply, egui::Button::new("Apply"))
            .on_hover_text("Reload the world with these packs")
            .on_disabled_hover_text(if pending {
                "Wait for the current load to finish"
            } else {
                "The world already uses these packs"
            })
            .clicked()
        {
            apply = true;
        }
    } else {
        ui.weak("Packs are used on the next Load.");
    }
    apply
}

fn pack_label(ui: &mut egui::Ui, path: &Path, info: &PackInfo, warn: egui::Color32) {
    let name = pack_name(path);
    let text = if info.warning() {
        egui::RichText::new(format!("⚠ {name}")).color(warn)
    } else {
        egui::RichText::new(name)
    };
    ui.label(text).on_hover_text(info.hover(path));
}

/// File or folder name of a pack.
pub fn pack_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn enable_order_and_moves() {
        let mut c = PackChoice::default();
        c.enable(&p("/r/a.zip"));
        c.enable(&p("/r/b.zip"));
        assert_eq!(c.enabled, [p("/r/b.zip"), p("/r/a.zip")]);
        // Stacking order is the reverse: the top of the list is pushed last.
        assert_eq!(c.stack_order(), [p("/r/a.zip"), p("/r/b.zip")]);
        c.move_down(0);
        assert_eq!(c.enabled, [p("/r/a.zip"), p("/r/b.zip")]);
        c.move_up(1);
        assert_eq!(c.enabled, [p("/r/b.zip"), p("/r/a.zip")]);
        // Out-of-range moves do nothing.
        c.move_up(0);
        c.move_down(1);
        c.move_up(9);
        assert_eq!(c.enabled, [p("/r/b.zip"), p("/r/a.zip")]);
        // Enabling an enabled pack moves it to the top.
        c.enable(&p("/r/a.zip"));
        assert_eq!(c.enabled, [p("/r/a.zip"), p("/r/b.zip")]);
        c.disable(&p("/r/a.zip"));
        assert_eq!(c.enabled, [p("/r/b.zip")]);
    }

    #[test]
    fn available_merges_found_and_added() {
        let mut c = PackChoice::default();
        c.add(p("/x/Zeta"));
        c.add(p("/x/alpha.zip"));
        c.disable(&p("/x/alpha.zip"));
        let found = [p("/r/Beta.zip"), p("/r/b.zip"), p("/x/alpha.zip")];
        // Zeta is enabled; alpha appears once; sorted by name ignoring case.
        assert_eq!(
            c.available(&found),
            [p("/x/alpha.zip"), p("/r/b.zip"), p("/r/Beta.zip")]
        );
        c.forget(&p("/x/Zeta"));
        assert!(c.enabled.is_empty());
        assert_eq!(c.added, [p("/x/alpha.zip")]);
    }

    #[test]
    fn choice_round_trips_and_tolerates_missing_fields() {
        let mut c = PackChoice::default();
        c.add(p("/x/pack"));
        let json = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<PackChoice>(&json).unwrap(), c);
        assert_eq!(
            serde_json::from_str::<PackChoice>("{}").unwrap(),
            PackChoice::default()
        );
    }

    #[test]
    fn pack_info_reports_missing_packs() {
        let info = PackInfo::read(Path::new("/definitely/not/here.zip"), None);
        assert!(info.broken && info.warning());
        assert_eq!(info.description, "Missing");
    }
}
