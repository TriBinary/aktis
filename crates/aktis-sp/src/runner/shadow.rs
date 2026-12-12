//! The shadow map (M6 task 3): its settings from the pack's `const`s and its targets
//! (`shadowtex0/1`, `shadowcolor0–7`). Iris (LGPL-3.0) is the behavioural reference; no
//! code copied.

use std::collections::BTreeMap;

use aktis_render::GpuContext;

use super::targets::{BufferSettings, DEPTH_COPY_FORMAT, DEPTH_FORMAT, pack_format};

/// Number of `shadowcolor` buffers packs can address (Iris: 8).
pub const SHADOW_COLORS: usize = 8;

/// Iris's defaults when a pack doesn't set them.
pub const DEFAULT_RESOLUTION: u32 = 1024;
/// Default `shadowDistance` (blocks).
pub const DEFAULT_DISTANCE: f32 = 160.0;
/// Default `shadowIntervalSize` (blocks).
pub const DEFAULT_INTERVAL: f32 = 2.0;

/// The shadow map's settings.
#[derive(Debug, Clone, PartialEq)]
pub struct ShadowSettings {
    /// `shadowMapResolution` (square), clamped to the device's texture size.
    pub resolution: u32,
    /// `shadowDistance`: half the shadow box, blocks.
    pub distance: f32,
    /// `shadowIntervalSize`: the shadow camera's centre moves in steps of this.
    pub interval: f32,
    /// `shadowcolorN`: format (default `RGBA`), clear (default true), clear colour
    /// (default white, as Iris).
    pub colors: [BufferSettings; SHADOW_COLORS],
    /// Shadow compares (`shadow2D`, `texture` on a `sampler2DShadow`) use GL's 2×2 linear
    /// filter: `shadowHardwareFiltering` (or `shadowHardwareFiltering0`) on and
    /// `shadowtex0Nearest` off. One setting for both maps (ADR 0017).
    pub compare_filter: bool,
    /// `shadowcolorNNearest`: sample shadowcolor N without filtering (default linear).
    pub color_nearest: [bool; SHADOW_COLORS],
}

impl ShadowSettings {
    /// Settings from the `const` declarations of every compiled program (later ones win),
    /// falling back to the pack's option defaults (`options`: name → default text) and
    /// Iris's defaults.
    pub fn from_consts<'a>(
        consts: impl IntoIterator<Item = &'a (String, String)>,
        options: &BTreeMap<String, String>,
        max_texture: u32,
    ) -> Self {
        let mut values: BTreeMap<&str, &str> = BTreeMap::new();
        for (k, v) in consts {
            values.insert(k, v);
        }
        let number = |name: &str| -> Option<f32> {
            values
                .get(name)
                .map(|v| v.to_string())
                .or_else(|| options.get(name).cloned())
                .and_then(|v| v.trim().trim_end_matches(['f', 'F']).parse().ok())
        };
        let resolution = number("shadowMapResolution")
            .map(|r| r.round().max(1.0) as u32)
            .unwrap_or(DEFAULT_RESOLUTION)
            .min(max_texture);
        let distance = number("shadowDistance").unwrap_or(DEFAULT_DISTANCE);
        let interval = number("shadowIntervalSize").unwrap_or(DEFAULT_INTERVAL);
        let colors = std::array::from_fn(|i| {
            let mut s = BufferSettings {
                clear_color: Some([1.0; 4]),
                ..BufferSettings::default()
            };
            let mut names = vec![format!("shadowcolor{i}")];
            if i == 0 {
                names.insert(0, "shadowcolor".to_string());
            }
            for name in &names {
                if let Some(f) = values.get(format!("{name}Format").as_str()) {
                    s.format = f.trim().to_string();
                }
                if let Some(c) = values.get(format!("{name}Clear").as_str()) {
                    s.clear = c.trim() != "false";
                }
                if let Some(c) = values.get(format!("{name}ClearColor").as_str())
                    && let Some(c) = super::targets::parse_vec4(c)
                {
                    s.clear_color = Some(c);
                }
            }
            s
        });
        let flag = |names: &[&str]| -> Option<bool> {
            names
                .iter()
                .filter_map(|n| values.get(n))
                .next_back()
                .map(|v| v.trim() == "true")
        };
        let hardware = |i: usize| {
            flag(&[&format!("shadowHardwareFiltering{i}")])
                .or(flag(&["shadowHardwareFiltering"]))
                .unwrap_or(false)
        };
        let tex_nearest = |i: usize| {
            let mut names = vec![
                format!("shadowtex{i}Nearest"),
                format!("shadow{i}MinMagNearest"),
            ];
            if i == 0 {
                names.insert(0, "shadowtexNearest".into());
            }
            flag(&names.iter().map(String::as_str).collect::<Vec<_>>()).unwrap_or(false)
        };
        let compare = |i: usize| hardware(i) && !tex_nearest(i);
        let compare_filter = compare(0);
        if compare(1) != compare_filter {
            log::warn!(
                "shadowtex1 asks for other shadow filtering than shadowtex0; Aktis uses \
                 shadowtex0's for both (ADR 0017)"
            );
        }
        let color_nearest = std::array::from_fn(|i| {
            let mut names = vec![
                format!("shadowcolor{i}Nearest"),
                format!("shadowColor{i}Nearest"),
                format!("shadowColor{i}MinMagNearest"),
            ];
            if i == 0 {
                names.insert(0, "shadowcolorNearest".into());
            }
            flag(&names.iter().map(String::as_str).collect::<Vec<_>>()).unwrap_or(false)
        });
        Self {
            resolution,
            distance,
            interval,
            colors,
            compare_filter,
            color_nearest,
        }
    }
}

/// The shadow-colour buffer a sampler or directive name refers to (`shadowcolor` = 0).
pub fn shadow_color_index(name: &str) -> Option<usize> {
    if name == "shadowcolor" {
        return Some(0);
    }
    let n: usize = name.strip_prefix("shadowcolor")?.parse().ok()?;
    (n < SHADOW_COLORS).then_some(n)
}

/// One shadow-colour buffer.
#[derive(Debug)]
pub struct ShadowColor {
    /// wgpu format.
    pub format: wgpu::TextureFormat,
    /// Whether samplers may filter it.
    pub filterable: bool,
    /// Main texture, and an alt texture when a `shadowcomp` pass writes the buffer or a
    /// program samples it while writing it as an image (M19 task 2).
    pub textures: Vec<wgpu::Texture>,
    /// Views of `textures`.
    pub views: Vec<wgpu::TextureView>,
}

/// The shadow map's targets (fixed size, made once per pack).
#[derive(Debug)]
pub struct ShadowTargets {
    /// Side length in texels.
    pub resolution: u32,
    /// The depth buffer the shadow programs draw into (`Depth32Float`).
    pub depth: wgpu::TextureView,
    /// Samplable copies (`R32Float`): `shadowtex0` (everything) and `shadowtex1` (before
    /// translucent geometry).
    pub copies: [(wgpu::Texture, wgpu::TextureView); 2],
    /// `shadowcolor0–7`, those some program writes or samples.
    pub colors: [Option<ShadowColor>; SHADOW_COLORS],
}

impl ShadowTargets {
    /// Creates the targets; `used[i]` = shadowcolor i is written or sampled, `alt[i]` = it
    /// gets an alt texture, `storage[i]` = it is bound as an image (`shadowcolorimgN`).
    pub fn new(
        gpu: &GpuContext,
        settings: &ShadowSettings,
        used: &[bool; SHADOW_COLORS],
        alt: &[bool; SHADOW_COLORS],
        storage: &[bool; SHADOW_COLORS],
    ) -> Self {
        let device = &gpu.device;
        let r = settings.resolution;
        let texture = |label: &str, format: wgpu::TextureFormat, usage: wgpu::TextureUsages| {
            let t = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: r,
                    height: r,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            });
            let v = t.create_view(&Default::default());
            (t, v)
        };
        let rt = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let (_, depth) = texture("shadow depth", DEPTH_FORMAT, rt);
        let copies = [
            texture("shadowtex0", DEPTH_COPY_FORMAT, rt),
            texture("shadowtex1", DEPTH_COPY_FORMAT, rt),
        ];
        let features = device.features();
        let colors = std::array::from_fn(|i| {
            used[i].then(|| {
                let (format, filterable) = pack_format(&settings.colors[i].format, features);
                let mut usage = rt | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST;
                if storage[i] {
                    usage |= wgpu::TextureUsages::STORAGE_BINDING;
                }
                let sides = if alt[i] { 2 } else { 1 };
                let (textures, views) = (0..sides)
                    .map(|side| texture(&format!("shadowcolor{i} side {side}"), format, usage))
                    .unzip();
                ShadowColor {
                    format,
                    filterable,
                    textures,
                    views,
                }
            })
        });
        Self {
            resolution: r,
            depth,
            copies,
            colors,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kv(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn settings_from_consts_options_and_defaults() {
        let none = ShadowSettings::from_consts(&[], &BTreeMap::new(), 16384);
        assert_eq!(
            (none.resolution, none.distance, none.interval),
            (1024, 160.0, 2.0)
        );
        assert_eq!(none.colors[3].format, "RGBA");
        assert_eq!(none.colors[3].clear_color, Some([1.0; 4]));

        let options: BTreeMap<String, String> = [
            ("shadowMapResolution".to_string(), "2048".to_string()),
            ("shadowDistance".to_string(), "192.0".to_string()),
        ]
        .into();
        let consts = kv(&[
            ("shadowDistance", "256.0f"),
            ("shadowIntervalSize", "4.0"),
            ("shadowcolor0Format", "RGBA16F"),
            ("shadowcolor1Clear", "false"),
            ("shadowcolorClearColor", "vec4(0.0, 0.0, 0.0, 1.0)"),
        ]);
        let s = ShadowSettings::from_consts(&consts, &options, 16384);
        assert_eq!(s.resolution, 2048, "option default");
        assert_eq!(s.distance, 256.0, "const wins over the option default");
        assert_eq!(s.interval, 4.0);
        assert_eq!(s.colors[0].format, "RGBA16F");
        assert_eq!(s.colors[0].clear_color, Some([0.0, 0.0, 0.0, 1.0]));
        assert!(!s.colors[1].clear && s.colors[2].clear);
        // Clamped to the device.
        let small = ShadowSettings::from_consts(&consts, &options, 1024);
        assert_eq!(small.resolution, 1024);
    }

    #[test]
    fn filtering_settings() {
        let none = ShadowSettings::from_consts(&[], &BTreeMap::new(), 16384);
        assert!(
            !none.compare_filter,
            "Iris's default: no hardware filtering"
        );
        assert_eq!(
            none.color_nearest, [false; SHADOW_COLORS],
            "linear by default"
        );

        let on = kv(&[("shadowHardwareFiltering", "true")]);
        assert!(ShadowSettings::from_consts(&on, &BTreeMap::new(), 16384).compare_filter);
        let per_map = kv(&[("shadowHardwareFiltering0", "true")]);
        assert!(ShadowSettings::from_consts(&per_map, &BTreeMap::new(), 16384).compare_filter);
        let nearest = kv(&[
            ("shadowHardwareFiltering", "true"),
            ("shadowtex0Nearest", "true"),
            ("shadowcolor1Nearest", "true"),
            ("shadowcolorNearest", "false"),
        ]);
        let s = ShadowSettings::from_consts(&nearest, &BTreeMap::new(), 16384);
        assert!(!s.compare_filter, "nearest turns the filter off");
        assert_eq!(s.color_nearest[..3], [false, true, false]);
        let off = kv(&[
            ("shadowHardwareFiltering", "true"),
            ("shadowHardwareFiltering0", "false"),
        ]);
        assert!(
            !ShadowSettings::from_consts(&off, &BTreeMap::new(), 16384).compare_filter,
            "the per-map setting wins"
        );
    }

    #[test]
    fn shadow_color_names() {
        assert_eq!(shadow_color_index("shadowcolor"), Some(0));
        assert_eq!(shadow_color_index("shadowcolor0"), Some(0));
        assert_eq!(shadow_color_index("shadowcolor7"), Some(7));
        assert_eq!(shadow_color_index("shadowcolor8"), None);
        assert_eq!(shadow_color_index("shadowtex0"), None);
    }
}
