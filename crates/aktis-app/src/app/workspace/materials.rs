//! Inspector › Materials (M14 task 1, ADR 0028): the scene's ordered material overrides,
//! Add (a search over the loaded world's blocks, then block tags, then groups) and Remove,
//! and the chosen override's fields. Path tracer only; not keyed.

use crate::strings::tr;
use aktis_scene::material::{GLASS_IOR, MAX_EMISSION, MAX_IOR, MAX_MATERIALS, MIN_IOR};
use aktis_scene::{MaterialGroup, MaterialOverride, MaterialTarget};

use crate::theme;

/// Most search results shown under the search field.
const MAX_RESULTS: usize = 8;

/// The tab's own state (not saved).
#[derive(Debug, Clone, Default)]
pub(in crate::app) struct MaterialsState {
    /// The search field.
    query: String,
    /// The override being edited.
    selected: Option<usize>,
}

impl MaterialsState {
    /// Opens override `i` (Inspect's Edit material, M21 task 5).
    pub(in crate::app) fn select(&mut self, i: usize) {
        self.selected = Some(i);
    }
}

/// What the search can add: the world's block ids, tag ids (without `#`).
pub(in crate::app) struct Candidates<'a> {
    pub blocks: Vec<&'a str>,
    pub tags: Vec<&'a str>,
}

/// Targets matching `query` (case-insensitive substring): blocks, then tags, then groups,
/// at most [`MAX_RESULTS`], leaving out those already in `taken`.
fn search(query: &str, c: &Candidates<'_>, taken: &[MaterialOverride]) -> Vec<MaterialTarget> {
    let q = query.trim().trim_start_matches('#').to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let blocks = c
        .blocks
        .iter()
        .filter(|b| b.contains(&q))
        .map(|b| MaterialTarget::Block((*b).to_owned()));
    let tags = c
        .tags
        .iter()
        .filter(|t| t.contains(&q))
        .map(|t| MaterialTarget::Tag((*t).to_owned()));
    let groups = MaterialGroup::ALL
        .into_iter()
        .filter(|g| g.id().contains(&q) || g.label().to_lowercase().contains(&q))
        .map(MaterialTarget::Group);
    blocks
        .chain(tags)
        .chain(groups)
        .filter(|t| !taken.iter().any(|o| &o.target == t))
        .take(MAX_RESULTS)
        .collect()
}

/// A field the override may set: a checkbox turns it on (at `default`) or off.
fn optional(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut Option<f32>,
    range: std::ops::RangeInclusive<f32>,
    default: f32,
) {
    theme::row(ui, label, |ui| {
        let mut on = value.is_some();
        if ui.checkbox(&mut on, "").changed() {
            *value = on.then_some(default);
        }
        if let Some(v) = value {
            theme::slider(ui, egui::Slider::new(v, range));
        }
    });
}

/// Draws the tab; edits `materials` in place.
pub(in crate::app) fn materials_ui(
    ui: &mut egui::Ui,
    materials: &mut Vec<MaterialOverride>,
    state: &mut MaterialsState,
    candidates: &Candidates<'_>,
) {
    state.selected = state.selected.filter(|&i| i < materials.len());
    theme::section(ui, tr().overrides);
    if materials.is_empty() {
        ui.weak(tr().none);
    }
    let mut remove = None;
    for (i, o) in materials.iter().enumerate() {
        ui.horizontal(|ui| {
            if ui
                .selectable_label(state.selected == Some(i), o.target.to_string())
                .clicked()
            {
                state.selected = (state.selected != Some(i)).then_some(i);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("−").on_hover_text(tr().remove).clicked() {
                    remove = Some(i);
                }
            });
        });
    }
    if let Some(i) = remove {
        materials.remove(i);
        state.selected = match state.selected {
            Some(s) if s == i => None,
            Some(s) if s > i => Some(s - 1),
            s => s,
        };
    }

    if materials.len() < MAX_MATERIALS {
        theme::rule(ui);
        theme::section(ui, tr().add);
        let response = ui.add(
            egui::TextEdit::singleline(&mut state.query)
                .hint_text(tr().block_tag_or_group)
                .desired_width(f32::INFINITY),
        );
        let results = search(&state.query, candidates, materials);
        let mut add = None;
        for t in &results {
            if ui.selectable_label(false, t.to_string()).clicked() {
                add = Some(t.clone());
            }
        }
        // Enter adds what was typed, also an id that isn't in the world.
        if add.is_none() && response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            add = results
                .first()
                .cloned()
                .or_else(|| MaterialTarget::parse(state.query.trim()));
        }
        if let Some(target) = add {
            materials.push(MaterialOverride::new(target));
            state.selected = Some(materials.len() - 1);
            state.query.clear();
        }
    }

    let Some(o) = state.selected.and_then(|i| materials.get_mut(i)) else {
        return;
    };
    theme::rule(ui);
    theme::section(ui, &o.target.to_string());
    optional(ui, tr().emission, &mut o.emission, 0.0..=MAX_EMISSION, 1.0);
    optional(ui, tr().smoothness, &mut o.smoothness, 0.0..=1.0, 0.5);
    optional(ui, tr().metalness, &mut o.metalness, 0.0..=1.0, 1.0);
    optional(ui, tr().ior, &mut o.ior, MIN_IOR..=MAX_IOR, GLASS_IOR);
    theme::row(ui, tr().refractive, |ui| {
        let mut on = o.refractive.is_some();
        if ui.checkbox(&mut on, "").changed() {
            o.refractive = on.then_some(true);
        }
        if let Some(r) = &mut o.refractive {
            theme::segmented(ui, r, &[(true, tr().on), (false, tr().off)]);
        }
    });
    optional(ui, tr().subsurface, &mut o.subsurface, 0.0..=1.0, 0.4);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_lists_blocks_then_tags_then_groups_without_taken() {
        let c = Candidates {
            blocks: vec!["minecraft:glass", "minecraft:glass_pane", "minecraft:stone"],
            tags: vec!["minecraft:impermeable", "mod:glass_like"],
        };
        let taken = vec![MaterialOverride::new(MaterialTarget::Block(
            "minecraft:glass_pane".into(),
        ))];
        let found: Vec<String> = search("Glass", &c, &taken)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(found, ["minecraft:glass", "#mod:glass_like", "group:glass"]);
        assert!(search("  ", &c, &[]).is_empty());
        assert_eq!(search("#impermeable", &c, &[]).len(), 1);
    }
}
