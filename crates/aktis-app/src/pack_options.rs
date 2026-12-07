//! The shader-pack options panel (M19 task 1): the pack's screens, sliders and profiles
//! from `shaders.properties`, labelled from its lang file. Edits go into the project's
//! option values for the pack; the app rebuilds the pack 0.5 s after the last edit.

use crate::strings::tr;
use aktis_sp::menu::{MenuItem, OptionMenu};
use aktis_sp::options::OptionSet;
use aktis_sp::{OptionValues, ShaderPack};

use crate::theme;

/// How long the build waits after the last edit (seconds).
pub const REBUILD_DELAY: f32 = 0.5;

/// The panel's place in the pack's screens.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PanelState {
    /// The panel is shown.
    pub open: bool,
    /// Sub-screens opened from the main screen, outermost first.
    pub path: Vec<String>,
}

/// What the panel asks the app to do.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PanelAction {
    /// The values changed.
    pub changed: bool,
    /// Close the panel.
    pub close: bool,
}

/// `values` with `name` set to `value`, cleaned (only values that differ from the defaults
/// stay, unknown names and invalid values go).
pub fn set_value(
    options: &OptionSet,
    values: &OptionValues,
    name: &str,
    value: &str,
) -> OptionValues {
    let mut out = values.clone();
    out.insert(name.to_owned(), value.to_owned());
    options.clean(&out)
}

/// Drops screens from `path` that the menu no longer has (options can hide screens).
pub fn valid_path(menu: &OptionMenu, path: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut screen = "";
    for name in path {
        let linked = menu
            .screens
            .get(screen)
            .is_some_and(|items| items.contains(&MenuItem::Screen(name.clone())));
        if !linked {
            break;
        }
        out.push(name.clone());
        screen = name;
    }
    out
}

/// Draws the panel for `pack` with `menu`, editing `values`.
pub fn ui(
    ui: &mut egui::Ui,
    pack: &ShaderPack,
    menu: &OptionMenu,
    values: &mut OptionValues,
    state: &mut PanelState,
) -> PanelAction {
    let mut action = PanelAction::default();
    let options = pack.options();
    state.path = valid_path(menu, &state.path);

    ui.horizontal(|ui| {
        ui.label(theme::strong(tr().pack_options));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("✕").on_hover_text(tr().close).clicked() {
                action.close = true;
            }
            if ui
                .add_enabled(!values.is_empty(), egui::Button::new(tr().reset).small())
                .on_hover_text(tr().pack_defaults)
                .clicked()
            {
                values.clear();
                action.changed = true;
            }
        });
    });
    ui.weak(pack.name());
    theme::rule(ui);

    // Breadcrumb: Main › Lighting › Shadows.
    if !state.path.is_empty() {
        ui.horizontal_wrapped(|ui| {
            if ui.link(tr().main).clicked() {
                state.path.clear();
            }
            let mut cut = None;
            for (i, name) in state.path.iter().enumerate() {
                ui.weak("›");
                let label = menu.lang.screen(name);
                if i + 1 == state.path.len() {
                    ui.label(label);
                } else if ui.link(label).clicked() {
                    cut = Some(i + 1);
                }
            }
            if let Some(n) = cut {
                state.path.truncate(n);
            }
        });
        ui.add_space(4.0);
    }

    let screen = state.path.last().cloned().unwrap_or_default();
    let items = menu.screens.get(&screen).cloned().unwrap_or_default();
    // Packs with profiles but no `<profile>` item get the picker at the top of the main
    // screen.
    let picker_placed = menu
        .screens
        .values()
        .flatten()
        .any(|i| *i == MenuItem::Profile);
    egui::ScrollArea::vertical().show(ui, |ui| {
        theme::no_widen(ui, |ui| {
            if screen.is_empty() && !picker_placed && !menu.profiles.is_empty() {
                profile_row(ui, menu, options, values, &mut action);
            }
            for item in &items {
                match item {
                    MenuItem::Empty => ui.add_space(8.0),
                    MenuItem::Profile => {
                        if !menu.profiles.is_empty() {
                            profile_row(ui, menu, options, values, &mut action);
                        }
                    }
                    MenuItem::Screen(name) => {
                        let button = egui::Button::new(format!("{} ›", menu.lang.screen(name)))
                            .min_size(egui::vec2(ui.available_width(), 0.0));
                        if ui.add(button).clicked() {
                            state.path.push(name.clone());
                        }
                    }
                    MenuItem::Option(name) => {
                        option_row(ui, menu, options, name, values, &mut action);
                    }
                }
            }
            if items.is_empty() {
                ui.weak(tr().no_options);
            }
        });
    });
    action
}

fn profile_row(
    ui: &mut egui::Ui,
    menu: &OptionMenu,
    options: &OptionSet,
    values: &mut OptionValues,
    action: &mut PanelAction,
) {
    let current = menu.current_profile(options, values);
    let text = current.map_or_else(|| tr().custom.to_owned(), |p| menu.lang.profile(p));
    theme::row(ui, tr().profile, |ui| {
        egui::ComboBox::from_id_salt("pack_profile")
            .selected_text(text)
            .width(ui.available_width())
            .truncate()
            .show_ui(ui, |ui| {
                for p in &menu.profiles {
                    let on = current == Some(p.name.as_str());
                    if ui
                        .selectable_label(on, menu.lang.profile(&p.name))
                        .clicked()
                        && !on
                    {
                        *values = menu.apply_profile(&p.name, options, values);
                        action.changed = true;
                    }
                }
            });
    });
}

fn option_row(
    ui: &mut egui::Ui,
    menu: &OptionMenu,
    options: &OptionSet,
    name: &str,
    values: &mut OptionValues,
    action: &mut PanelAction,
) {
    let label = menu.lang.option(name);
    let tip = menu
        .lang
        .option_comment(name)
        .map(str::to_owned)
        .or_else(|| {
            options
                .booleans
                .get(name)
                .and_then(|b| b.comment.clone())
                .or_else(|| options.values.get(name).and_then(|v| v.comment.clone()))
        });
    let with_tip = |r: egui::Response| match &tip {
        Some(t) => r.on_hover_text(t),
        None => r,
    };
    if options.booleans.contains_key(name) {
        let mut on = options.bool_value(name, values).unwrap_or(false);
        if with_tip(ui.checkbox(&mut on, label)).changed() {
            *values = set_value(options, values, name, &on.to_string());
            action.changed = true;
        }
        return;
    }
    let Some(opt) = options.values.get(name) else {
        return;
    };
    let current = options.value(name, values).unwrap_or_default();
    let mut picked = None;
    with_tip(
        theme::row(ui, &label, |ui| {
            if menu.sliders.contains(name) && opt.allowed.len() > 1 {
                let mut index = opt.allowed.iter().position(|v| *v == current).unwrap_or(0);
                let last = opt.allowed.len() - 1;
                let response = theme::slider(
                    ui,
                    egui::Slider::new(&mut index, 0..=last)
                        .show_value(true)
                        .custom_formatter(|i, _| {
                            let i = (i.round() as usize).min(last);
                            menu.lang.value(name, &opt.allowed[i])
                        })
                        .custom_parser(|text| {
                            opt.allowed
                                .iter()
                                .position(|v| v == text || menu.lang.value(name, v) == text)
                                .map(|i| i as f64)
                        }),
                );
                if response.changed() {
                    picked = Some(opt.allowed[index.min(last)].clone());
                }
                response
            } else {
                egui::ComboBox::from_id_salt(("pack_option", name))
                    .selected_text(menu.lang.value(name, &current))
                    .width(ui.available_width())
                    .truncate()
                    .show_ui(ui, |ui| {
                        for v in &opt.allowed {
                            if ui
                                .selectable_label(*v == current, menu.lang.value(name, v))
                                .clicked()
                            {
                                picked = Some(v.clone());
                            }
                        }
                    })
                    .response
            }
        })
        .inner,
    );
    if let Some(v) = picked
        && v != current
    {
        *values = set_value(options, values, name, &v);
        action.changed = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aktis_sp::properties::ShaderProperties;

    fn options() -> OptionSet {
        OptionSet::discover([(
            "s.glsl",
            "#define A // [on]\n#define LEVEL 1 // [1 2 3]\n#ifdef A\n#endif\n",
        )])
    }

    #[test]
    fn set_value_keeps_only_changes() {
        let o = options();
        let v = set_value(&o, &OptionValues::new(), "LEVEL", "3");
        assert_eq!(v.get("LEVEL").map(String::as_str), Some("3"));
        let v = set_value(&o, &v, "LEVEL", "1");
        assert!(v.is_empty(), "back at the default");
        let v = set_value(&o, &v, "A", "false");
        assert_eq!(v.get("A").map(String::as_str), Some("false"));
        let mut junk = v.clone();
        junk.insert("FROM_IRIS".into(), "1".into());
        assert_eq!(set_value(&o, &junk, "LEVEL", "2").len(), 2, "junk dropped");
    }

    #[test]
    fn stale_screens_leave_the_path() {
        let p = ShaderProperties::parse(
            "screen = [X]\nscreen.X = [Y] LEVEL\nscreen.Y = A\n",
            &mut Default::default(),
        );
        let menu = OptionMenu::build(&p, &options(), None);
        let path = vec!["X".to_owned(), "Y".to_owned()];
        assert_eq!(valid_path(&menu, &path), path);
        let wrong = vec!["X".to_owned(), "Z".to_owned(), "Y".to_owned()];
        assert_eq!(valid_path(&menu, &wrong), ["X"]);
        assert!(
            valid_path(&menu, &["Y".to_owned()]).is_empty(),
            "not linked from main"
        );
    }
}
