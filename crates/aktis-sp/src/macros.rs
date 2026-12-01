//! The preprocessor macros a shader pack sees, as Iris defines them (`MC_VERSION`,
//! `MC_RENDER_STAGE_*`, …). Re-implemented from Iris's documented behaviour (Iris is
//! LGPL-3.0; no code copied). See `docs/subsystems/shader-packs.md` → "Standard macros".

/// What Aktis tells packs about the "game" they run in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Environment {
    /// Minecraft version string, e.g. `"26.3"` or `"1.21.4"`; gives `MC_VERSION`.
    pub minecraft_version: String,
    /// Far terrain is drawn through the pack's `dh_*` programs (M8 task 8): defines
    /// `DISTANT_HORIZONS` for every program, as Iris does when Distant Horizons runs.
    pub distant_horizons: bool,
}

impl Default for Environment {
    fn default() -> Self {
        Self {
            minecraft_version: "26.3".into(),
            distant_horizons: false,
        }
    }
}

/// The Iris release whose behaviour Aktis follows (`IRIS_VERSION`).
pub const IRIS_VERSION: &str = "1.11.4";

/// Render stages in Iris's order; `MC_RENDER_STAGE_<NAME>` is the index.
pub const RENDER_STAGES: &[&str] = &[
    "NONE",
    "SKY",
    "SUNSET",
    "CUSTOM_SKY",
    "SUN",
    "MOON",
    "STARS",
    "VOID",
    "TERRAIN_SOLID",
    "TERRAIN_CUTOUT_MIPPED",
    "TERRAIN_CUTOUT",
    "ENTITIES",
    "BLOCK_ENTITIES",
    "DESTROY",
    "OUTLINE",
    "DEBUG",
    "HAND_SOLID",
    "TERRAIN_TRANSLUCENT",
    "TRIPWIRE",
    "PARTICLES",
    "CLOUDS",
    "RAIN_SNOW",
    "WORLD_BORDER",
    "HAND_TRANSLUCENT",
];

/// Distant Horizons material ids (`DH_BLOCK_*`), defined whether or not DH is present.
const DH_BLOCKS: &[&str] = &[
    "UNKNOWN",
    "LEAVES",
    "STONE",
    "WOOD",
    "METAL",
    "DIRT",
    "LAVA",
    "DEEPSLATE",
    "SNOW",
    "SAND",
    "TERRACOTTA",
    "NETHER_STONE",
    "WATER",
    "GRASS",
    "AIR",
    "ILLUMINATED",
];

/// `major.minor[.patch]` → `MMmmpp` with minor and patch padded to two digits, as OptiFine
/// and Iris write versions: `"26.3"` → `"260300"`, `"1.21.4"` → `"12104"`.
/// `None` without at least a major and a minor part.
pub fn version_number(version: &str) -> Option<String> {
    let mut parts = version.split('.');
    let major = parts.next().filter(|p| !p.is_empty())?;
    let minor = parts.next().filter(|p| !p.is_empty())?;
    let patch = parts.next().unwrap_or("0");
    let pad = |p: &str| {
        if p.len() == 1 {
            format!("0{p}")
        } else {
            p.to_string()
        }
    };
    Some(format!("{major}{}{}", pad(minor), pad(patch)))
}

/// Every standard macro as (name, value); value `""` for a bare `#define`.
///
/// Differences from Iris (Aktis isn't OpenGL and has no game around it): `MC_GL_VERSION`
/// and `MC_GLSL_VERSION` are fixed at 460, the GPU is `MC_GL_VENDOR_OTHER` /
/// `MC_GL_RENDERER_OTHER`, no `MC_GL_ARB_*` extension macros, no mod macros except
/// `DISTANT_HORIZONS` when far terrain is drawn ([`Environment::distant_horizons`]; not
/// `DISTANT_HORIZONS_TEXTURES`), and nothing Aktis can't honour yet
/// (`IRIS_HAS_TRANSLUCENCY_SORTING`, `IRIS_TAG_SUPPORT`, `MC_TEXTURE_FORMAT_*`).
pub fn standard_macros(env: &Environment) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut define = |name: &str, value: &str| out.push((name.to_string(), value.to_string()));
    let mc = version_number(&env.minecraft_version).unwrap_or_else(|| {
        log::warn!(
            "can't read Minecraft version {:?}; using 26.3",
            env.minecraft_version
        );
        "260300".into()
    });
    define("MC_VERSION", &mc);
    define("MC_MIPMAP_LEVEL", "4");
    define(
        "IRIS_VERSION",
        &version_number(IRIS_VERSION).expect("valid Iris version"),
    );
    define("MC_GL_VERSION", "460");
    define("MC_GLSL_VERSION", "460");
    define(
        if cfg!(target_os = "macos") {
            "MC_OS_MAC"
        } else if cfg!(target_os = "windows") {
            "MC_OS_WINDOWS"
        } else if cfg!(target_os = "linux") {
            "MC_OS_LINUX"
        } else {
            "MC_OS_UNKNOWN"
        },
        "",
    );
    define("MC_GL_VENDOR_OTHER", "");
    define("MC_GL_RENDERER_OTHER", "");
    define("IS_IRIS", "");
    define("IRIS_REQUIRES_SEPARATE_ENTITY_DRAWS", "");
    define("MAX_COLOR_BUFFERS", "16");
    if env.distant_horizons {
        define("DISTANT_HORIZONS", "");
    }
    for (i, name) in DH_BLOCKS.iter().enumerate() {
        define(&format!("DH_BLOCK_{name}"), &i.to_string());
    }
    define("MC_NORMAL_MAP", "");
    define("MC_SPECULAR_MAP", "");
    define("MC_RENDER_QUALITY", "1.0");
    define("MC_SHADOW_QUALITY", "1.0");
    define("MC_HAND_DEPTH", "0.125");
    for (i, stage) in RENDER_STAGES.iter().enumerate() {
        define(&format!("MC_RENDER_STAGE_{stage}"), &i.to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_numbers_follow_the_optifine_format() {
        assert_eq!(version_number("26.3").as_deref(), Some("260300"));
        assert_eq!(version_number("26.1.2").as_deref(), Some("260102"));
        assert_eq!(version_number("1.21.4").as_deref(), Some("12104"));
        assert_eq!(version_number("1.20").as_deref(), Some("12000"));
        assert_eq!(version_number("1.11.4").as_deref(), Some("11104"));
        assert_eq!(version_number("26"), None);
        assert_eq!(version_number(""), None);
    }

    #[test]
    fn standard_macros_contain_the_expected_values() {
        let m = standard_macros(&Environment::default());
        let get = |n: &str| m.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
        assert_eq!(get("MC_VERSION"), Some("260300"));
        assert_eq!(get("IRIS_VERSION"), Some("11104"));
        assert_eq!(get("MC_RENDER_STAGE_NONE"), Some("0"));
        assert_eq!(get("MC_RENDER_STAGE_STARS"), Some("6"));
        assert_eq!(get("MC_RENDER_STAGE_TERRAIN_TRANSLUCENT"), Some("17"));
        assert_eq!(get("MC_RENDER_STAGE_HAND_TRANSLUCENT"), Some("23"));
        assert_eq!(get("DH_BLOCK_ILLUMINATED"), Some("15"));
        assert_eq!(get("IS_IRIS"), Some(""));
        let names: std::collections::BTreeSet<_> = m.iter().map(|(k, _)| k).collect();
        assert_eq!(names.len(), m.len(), "no duplicates");
        assert_eq!(get("DISTANT_HORIZONS"), None);
        let custom = standard_macros(&Environment {
            minecraft_version: "1.21.4".into(),
            distant_horizons: true,
        });
        assert_eq!(custom[0], ("MC_VERSION".into(), "12104".into()));
        assert!(
            custom
                .iter()
                .any(|(k, v)| k == "DISTANT_HORIZONS" && v.is_empty())
        );
    }
}
