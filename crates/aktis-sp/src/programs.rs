//! The programs of a shader pack: which exist in a folder, which are enabled, and the
//! fallback chain used when one is missing (`gbuffers_water` → `gbuffers_terrain` →
//! `gbuffers_textured_lit` → `gbuffers_textured` → `gbuffers_basic`).
//!
//! Program names and fallbacks follow OptiFine's documentation and Iris's behaviour; the
//! table is in `docs/subsystems/shader-packs.md` → "Programs".

use std::collections::{BTreeMap, BTreeSet};

/// A shader stage file of a program, by extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stage {
    /// `.vsh`
    Vertex,
    /// `.tcs` (tessellation control; parsed, not supported by wgpu)
    TessControl,
    /// `.tes` (tessellation evaluation; parsed, not supported by wgpu)
    TessEval,
    /// `.gsh` (geometry; parsed, not supported by wgpu)
    Geometry,
    /// `.fsh`
    Fragment,
    /// `.csh`
    Compute,
}

impl Stage {
    /// The stage for a file extension (`"vsh"` → `Vertex`).
    pub fn from_extension(ext: &str) -> Option<Stage> {
        Some(match ext {
            "vsh" => Stage::Vertex,
            "tcs" => Stage::TessControl,
            "tes" => Stage::TessEval,
            "gsh" => Stage::Geometry,
            "fsh" => Stage::Fragment,
            "csh" => Stage::Compute,
            _ => return None,
        })
    }

    /// The file extension (`Vertex` → `"vsh"`).
    pub fn extension(self) -> &'static str {
        match self {
            Stage::Vertex => "vsh",
            Stage::TessControl => "tcs",
            Stage::TessEval => "tes",
            Stage::Geometry => "gsh",
            Stage::Fragment => "fsh",
            Stage::Compute => "csh",
        }
    }
}

/// Single (non-array) programs and their fallbacks, in pipeline order.
pub const PROGRAMS: &[(&str, Option<&str>)] = &[
    ("shadow", None),
    ("shadow_solid", Some("shadow")),
    ("shadow_cutout", Some("shadow")),
    ("shadow_water", Some("shadow")),
    ("shadow_entities", Some("shadow")),
    ("shadow_lightning", Some("shadow_entities")),
    ("shadow_block", Some("shadow")),
    ("gbuffers_basic", None),
    ("gbuffers_line", Some("gbuffers_basic")),
    ("gbuffers_textured", Some("gbuffers_basic")),
    ("gbuffers_textured_lit", Some("gbuffers_textured")),
    ("gbuffers_skybasic", Some("gbuffers_basic")),
    ("gbuffers_skytextured", Some("gbuffers_textured")),
    ("gbuffers_clouds", Some("gbuffers_textured")),
    ("gbuffers_terrain", Some("gbuffers_textured_lit")),
    ("gbuffers_terrain_solid", Some("gbuffers_terrain")),
    ("gbuffers_terrain_cutout", Some("gbuffers_terrain")),
    ("gbuffers_damagedblock", Some("gbuffers_terrain")),
    ("gbuffers_block", Some("gbuffers_terrain")),
    ("gbuffers_block_translucent", Some("gbuffers_block")),
    ("gbuffers_beaconbeam", Some("gbuffers_textured")),
    ("gbuffers_item", Some("gbuffers_textured_lit")),
    ("gbuffers_entities", Some("gbuffers_textured_lit")),
    ("gbuffers_entities_translucent", Some("gbuffers_entities")),
    ("gbuffers_lightning", Some("gbuffers_entities")),
    ("gbuffers_particles", Some("gbuffers_textured_lit")),
    ("gbuffers_particles_translucent", Some("gbuffers_particles")),
    ("gbuffers_entities_glowing", Some("gbuffers_entities")),
    ("gbuffers_armor_glint", Some("gbuffers_textured")),
    ("gbuffers_spidereyes", Some("gbuffers_textured")),
    ("gbuffers_hand", Some("gbuffers_textured_lit")),
    ("gbuffers_weather", Some("gbuffers_textured_lit")),
    ("gbuffers_water", Some("gbuffers_terrain")),
    ("gbuffers_hand_water", Some("gbuffers_hand")),
    ("dh_terrain", None),
    ("dh_water", Some("dh_terrain")),
    ("dh_generic", Some("dh_terrain")),
    ("dh_shadow", None),
    ("final", None),
];

/// Pass groups (full-screen or compute), in pipeline order. Index 0 is the bare name
/// (`composite`), indices 1–99 append the number (`composite1`).
pub const PASS_GROUPS: &[&str] = &[
    "setup",
    "begin",
    "shadowcomp",
    "prepare",
    "deferred",
    "composite",
];

/// Highest pass index in a group.
pub const MAX_PASS_INDEX: u32 = 99;

/// What a program name means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgramKind {
    /// One of [`PROGRAMS`].
    Single,
    /// Pass `index` of a [`PASS_GROUPS`] group.
    Pass {
        /// Group name (`"composite"`).
        group: &'static str,
        /// 0–99.
        index: u32,
    },
    /// A name Aktis doesn't know (a mod's program such as `clrwl_gbuffers`); kept but not
    /// used. Compute variants such as `composite_a` are classified by [`compute_base`].
    Other,
}

/// Classifies a program name.
pub fn program_kind(name: &str) -> ProgramKind {
    if PROGRAMS.iter().any(|(n, _)| *n == name) {
        return ProgramKind::Single;
    }
    for group in PASS_GROUPS {
        if let Some(rest) = name.strip_prefix(group) {
            if rest.is_empty() {
                return ProgramKind::Pass { group, index: 0 };
            }
            if !rest.starts_with('0')
                && let Ok(index) = rest.parse::<u32>()
                && (1..=MAX_PASS_INDEX).contains(&index)
            {
                return ProgramKind::Pass { group, index };
            }
        }
    }
    ProgramKind::Other
}

/// A pass's program name: index 0 is the bare group name (`composite`), others append the
/// index (`composite3`).
pub fn pass_name(group: &str, index: u32) -> String {
    if index == 0 {
        group.to_string()
    } else {
        format!("{group}{index}")
    }
}

/// The fallback of a single program (`gbuffers_water` → `gbuffers_terrain`).
pub fn fallback(name: &str) -> Option<&'static str> {
    PROGRAMS
        .iter()
        .find(|(n, _)| *n == name)
        .and_then(|(_, f)| *f)
}

/// The stage files of one program in one folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramSource {
    /// Program name (`gbuffers_terrain`).
    pub name: String,
    /// What the name means.
    pub kind: ProgramKind,
    /// Stage → file path below `shaders/` (`world0/gbuffers_terrain.fsh`).
    pub stages: BTreeMap<Stage, String>,
}

impl ProgramSource {
    /// Has a vertex and a fragment stage (a drawable program).
    pub fn is_graphics(&self) -> bool {
        self.stages.contains_key(&Stage::Vertex) && self.stages.contains_key(&Stage::Fragment)
    }

    /// Has a compute stage (programs in [`ProgramSet::computes`]).
    pub fn is_compute(&self) -> bool {
        self.stages.contains_key(&Stage::Compute)
    }
}

/// Splits a compute file stem into its program and letter: `composite_a` →
/// (`composite`, `Some('a')`), `composite2` → (`composite2`, `None`). Only `_a`…`_z` count.
pub fn compute_base(stem: &str) -> (&str, Option<char>) {
    if let Some((base, letter)) = stem.rsplit_once('_')
        && let [c] = letter.as_bytes()
        && c.is_ascii_lowercase()
        && program_kind(base) != ProgramKind::Other
    {
        return (base, Some(char::from(*c)));
    }
    (stem, None)
}

/// The programs of one folder (a dimension folder such as `world0`, or the pack root).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramSet {
    /// Folder below `shaders/` (`"world0"`, `""` for the root).
    pub folder: String,
    /// Every drawable program's stage files (all but `.csh`), enabled or not, by name.
    pub programs: BTreeMap<String, ProgramSource>,
    /// Every compute program (`.csh`, M19 task 2), enabled or not, by file stem
    /// (`composite`, `composite_a`, `setup1`); `kind` is that of the program it belongs
    /// to (`composite_a` → composite pass 0).
    pub computes: BTreeMap<String, ProgramSource>,
    /// Programs switched off by `program.<name>.enabled` (drawable and compute stems).
    pub disabled: BTreeSet<String>,
}

impl ProgramSet {
    /// Groups the shader files directly in `folder` (paths below `shaders/`) into programs.
    /// `enabled(name)` decides `program.<name>.enabled`.
    pub fn from_files<'a>(
        folder: &str,
        files: impl IntoIterator<Item = &'a str>,
        enabled: impl Fn(&str) -> bool,
    ) -> Self {
        let prefix = if folder.is_empty() {
            String::new()
        } else {
            format!("{folder}/")
        };
        let mut programs: BTreeMap<String, ProgramSource> = BTreeMap::new();
        let mut computes: BTreeMap<String, ProgramSource> = BTreeMap::new();
        for path in files {
            let Some(rest) = path.strip_prefix(&prefix) else {
                continue;
            };
            if rest.contains('/') {
                continue;
            }
            let Some((stem, ext)) = rest.rsplit_once('.') else {
                continue;
            };
            let Some(stage) = Stage::from_extension(ext) else {
                continue;
            };
            if stage == Stage::Compute {
                let (base, _) = compute_base(stem);
                computes.insert(
                    stem.to_string(),
                    ProgramSource {
                        name: stem.to_string(),
                        kind: program_kind(base),
                        stages: BTreeMap::from([(stage, path.to_string())]),
                    },
                );
                continue;
            }
            programs
                .entry(stem.to_string())
                .or_insert_with(|| ProgramSource {
                    name: stem.to_string(),
                    kind: program_kind(stem),
                    stages: BTreeMap::new(),
                })
                .stages
                .insert(stage, path.to_string());
        }
        let disabled = programs
            .keys()
            .chain(computes.keys())
            .filter(|n| !enabled(n))
            .cloned()
            .collect();
        Self {
            folder: folder.to_string(),
            programs,
            computes,
            disabled,
        }
    }

    /// The program `name` if it exists, is enabled and can be drawn.
    pub fn get(&self, name: &str) -> Option<&ProgramSource> {
        let p = self.programs.get(name)?;
        (p.is_graphics() && !self.disabled.contains(name)).then_some(p)
    }

    /// The enabled compute programs that run with program `name` (a pass such as
    /// `composite1`, or `final`), in order: `<name>.csh`, then `<name>_a.csh` … `_z` up to
    /// the first missing letter, as Iris does. `setup` passes have only `<name>.csh`.
    pub fn computes_for(&self, name: &str) -> Vec<&ProgramSource> {
        let mut out = Vec::new();
        let mut stems = vec![name.to_string()];
        let lettered = !matches!(program_kind(name), ProgramKind::Pass { group: "setup", .. });
        if lettered {
            stems.extend(('a'..='z').map(|c| format!("{name}_{c}")));
        }
        for (i, stem) in stems.iter().enumerate() {
            let Some(p) = self.computes.get(stem) else {
                if i == 0 {
                    continue; // letters may follow without a bare `<name>.csh`
                }
                break;
            };
            if !self.disabled.contains(stem) {
                out.push(p);
            }
        }
        out
    }

    /// Pass indices of a group that have an enabled drawable pass or compute programs, in
    /// order (M19 task 2: a pass may be compute only).
    pub fn pass_indices(&self, group: &str) -> Vec<u32> {
        let mut out: BTreeSet<u32> = BTreeSet::new();
        for p in self.programs.values().chain(self.computes.values()) {
            if let ProgramKind::Pass { group: g, index } = p.kind
                && g == group
            {
                let name = pass_name(group, index);
                if self.get(&name).is_some() || !self.computes_for(&name).is_empty() {
                    out.insert(index);
                }
            }
        }
        out.into_iter().collect()
    }

    /// The program used for `name`: itself, else the first usable one along its fallback
    /// chain; `None` when nothing in the chain is usable (the geometry isn't drawn).
    pub fn resolve(&self, name: &str) -> Option<&ProgramSource> {
        let mut current = Some(name);
        while let Some(n) = current {
            if let Some(p) = self.get(n).filter(|p| p.is_graphics()) {
                return Some(p);
            }
            current = fallback(n);
        }
        None
    }

    /// The usable passes of a group (`"composite"`) in index order.
    pub fn passes(&self, group: &str) -> Vec<&ProgramSource> {
        let mut passes: Vec<(u32, &ProgramSource)> = self
            .programs
            .values()
            .filter_map(|p| match p.kind {
                ProgramKind::Pass { group: g, index } if g == group => Some((index, p)),
                _ => None,
            })
            .filter(|(_, p)| self.get(&p.name).is_some())
            .collect();
        passes.sort_by_key(|(i, _)| *i);
        passes.into_iter().map(|(_, p)| p).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_program_names() {
        assert_eq!(program_kind("gbuffers_water"), ProgramKind::Single);
        assert_eq!(program_kind("final"), ProgramKind::Single);
        assert_eq!(
            program_kind("composite"),
            ProgramKind::Pass {
                group: "composite",
                index: 0
            }
        );
        assert_eq!(
            program_kind("deferred12"),
            ProgramKind::Pass {
                group: "deferred",
                index: 12
            }
        );
        assert_eq!(program_kind("composite100"), ProgramKind::Other);
        assert_eq!(program_kind("composite01"), ProgramKind::Other);
        assert_eq!(program_kind("composite_a"), ProgramKind::Other);
        assert_eq!(program_kind("clrwl_gbuffers"), ProgramKind::Other);
    }

    #[test]
    fn fallback_table_is_consistent() {
        let names: BTreeSet<_> = PROGRAMS.iter().map(|(n, _)| *n).collect();
        assert_eq!(names.len(), PROGRAMS.len(), "no duplicates");
        for (name, fb) in PROGRAMS {
            if let Some(fb) = fb {
                assert!(names.contains(fb), "{name} falls back to unknown {fb}");
                let pos = |n: &str| PROGRAMS.iter().position(|(x, _)| *x == n);
                assert!(pos(fb) < pos(name), "{fb} is listed before {name}");
            }
        }
        assert_eq!(fallback("gbuffers_water"), Some("gbuffers_terrain"));
        assert_eq!(fallback("gbuffers_basic"), None);
    }

    fn set(disabled: &[&str]) -> ProgramSet {
        let files = [
            "world0/gbuffers_textured.vsh",
            "world0/gbuffers_textured.fsh",
            "world0/gbuffers_terrain.vsh",
            "world0/gbuffers_terrain.fsh",
            "world0/gbuffers_water.fsh", // no vertex stage: not drawable
            "world0/composite.vsh",
            "world0/composite.fsh",
            "world0/composite2.vsh",
            "world0/composite2.fsh",
            "world0/composite10.vsh",
            "world0/composite10.fsh",
            "world0/shadowcomp.csh",
            "world0/composite.csh",
            "world0/composite_a.csh",
            "world0/composite_b.csh",
            "world0/composite_d.csh",
            "world0/composite4_a.csh",
            "world0/setup1.csh",
            "world0/setup1_a.csh",
            "world0/final.csh",
            "world0/voxy_opaque.glsl",
            "world0/sub/composite3.fsh",
            "gbuffers_basic.vsh",
            "gbuffers_basic.fsh",
        ];
        let off: Vec<String> = disabled.iter().map(|s| s.to_string()).collect();
        ProgramSet::from_files("world0", files, move |n| !off.iter().any(|o| o == n))
    }

    #[test]
    fn groups_files_and_resolves_fallbacks() {
        let s = set(&[]);
        assert_eq!(s.programs.len(), 6, "{:?}", s.programs.keys());
        assert_eq!(
            s.resolve("gbuffers_water").unwrap().name,
            "gbuffers_terrain"
        );
        assert_eq!(
            s.resolve("gbuffers_hand").unwrap().name,
            "gbuffers_textured"
        );
        assert!(
            s.resolve("gbuffers_basic").is_none(),
            "root files aren't in world0"
        );
        assert!(s.get("shadowcomp").is_none(), "compute only");
        let names = |v: Vec<&ProgramSource>| -> Vec<String> {
            v.into_iter().map(|p| p.name.clone()).collect()
        };
        assert_eq!(names(s.computes_for("shadowcomp")), ["shadowcomp"]);
        assert_eq!(
            names(s.computes_for("composite")),
            ["composite", "composite_a", "composite_b"],
            "letters stop at the first gap"
        );
        assert_eq!(names(s.computes_for("composite4")), ["composite4_a"]);
        assert_eq!(
            names(s.computes_for("setup1")),
            ["setup1"],
            "setup has no letters"
        );
        assert_eq!(names(s.computes_for("final")), ["final"]);
        assert_eq!(s.computes["composite_a"].kind, program_kind("composite"));
        assert_eq!(s.pass_indices("composite"), [0, 2, 4, 10]);
        assert_eq!(s.pass_indices("setup"), [1]);
        assert_eq!(compute_base("composite_a"), ("composite", Some('a')));
        assert_eq!(compute_base("composite10_z"), ("composite10", Some('z')));
        assert_eq!(compute_base("my_a"), ("my_a", None));
        assert_eq!(compute_base("composite_ab"), ("composite_ab", None));
        let passes: Vec<_> = s
            .passes("composite")
            .iter()
            .map(|p| p.name.as_str())
            .collect();
        assert_eq!(passes, ["composite", "composite2", "composite10"]);
        let terrain = &s.programs["gbuffers_terrain"];
        assert_eq!(
            terrain.stages[&Stage::Fragment],
            "world0/gbuffers_terrain.fsh"
        );
    }

    #[test]
    fn disabled_programs_fall_back_or_drop_out() {
        let s = set(&["gbuffers_terrain", "composite2", "composite_a"]);
        assert_eq!(
            s.resolve("gbuffers_water").unwrap().name,
            "gbuffers_textured"
        );
        let passes: Vec<_> = s
            .passes("composite")
            .iter()
            .map(|p| p.name.as_str())
            .collect();
        assert_eq!(passes, ["composite", "composite10"]);
        assert!(s.disabled.contains("composite2"));
        let computes: Vec<_> = s
            .computes_for("composite")
            .iter()
            .map(|p| p.name.as_str())
            .collect();
        assert_eq!(
            computes,
            ["composite", "composite_b"],
            "a disabled letter is skipped"
        );
    }

    #[test]
    fn root_folder_programs() {
        let s = ProgramSet::from_files(
            "",
            [
                "gbuffers_basic.vsh",
                "gbuffers_basic.fsh",
                "world0/final.fsh",
            ],
            |_| true,
        );
        assert_eq!(s.programs.len(), 1);
        assert!(s.resolve("gbuffers_terrain").is_some());
    }

    #[test]
    fn stage_extensions_round_trip() {
        for ext in ["vsh", "tcs", "tes", "gsh", "fsh", "csh"] {
            assert_eq!(Stage::from_extension(ext).unwrap().extension(), ext);
        }
        assert_eq!(Stage::from_extension("glsl"), None);
    }
}
