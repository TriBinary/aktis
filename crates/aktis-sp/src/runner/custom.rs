//! Custom textures from `shaders.properties` (M6 task 6, M19 task 3):
//! `texture.<stage>.<name>`, `customTexture.<name>` and `texture.noise`. A value is a PNG
//! below `shaders/`, a raw binary file with its layout (`runner::raw`), or a resource
//! location (`namespace:path`) read from the world's asset stack;
//! `minecraft:textures/atlas/blocks.png` is the block atlas. Iris (LGPL-3.0) is the
//! behavioural reference; no code copied.

use aktis_assets::AssetStack;
use aktis_render::GpuContext;

use super::SamplerKind;
use super::raw::{self, RawSpec};
use super::resources::{Tex, texture_with};
use super::targets::buffer_index;
use crate::pack::ShaderPack;
use crate::properties::ShaderProperties;

/// The program group a `texture.<stage>.<name>` line applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TextureStage {
    /// `gbuffers`: every gbuffers program, the sky and the shadow programs (as Iris).
    Gbuffers,
    /// `setup` compute programs.
    Setup,
    /// `begin` passes.
    Begin,
    /// `shadowcomp` passes.
    ShadowComp,
    /// `prepare` passes.
    Prepare,
    /// `deferred` passes.
    Deferred,
    /// `composite` passes and `final` (as Iris), with their compute programs.
    Composite,
}

impl TextureStage {
    /// The stage a program role belongs to.
    pub(super) fn of_role(role: &str) -> Self {
        match role {
            "setup" => Self::Setup,
            "begin" => Self::Begin,
            "shadowcomp" => Self::ShadowComp,
            "prepare" => Self::Prepare,
            "deferred" => Self::Deferred,
            "composite" | "final" | "final_compute" => Self::Composite,
            _ => Self::Gbuffers,
        }
    }
}

/// Where a custom texture's data comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Origin {
    /// A file below `shaders/`.
    Pack(String),
    /// A resource location: `assets/<namespace>/<path>` in the asset stack.
    Resource(String),
    /// `minecraft:textures/atlas/blocks.png`: the block atlas.
    BlockAtlas,
}

impl Origin {
    /// `namespace:path` → a resource origin (the atlas for the block atlas); anything else
    /// is a pack path.
    fn parse(path: &str) -> Result<Self, String> {
        let Some((ns, rest)) = path.split_once(':') else {
            return Ok(Self::Pack(path.trim_start_matches('/').to_string()));
        };
        if ns == "minecraft" && rest == "textures/atlas/blocks.png" {
            return Ok(Self::BlockAtlas);
        }
        if rest.starts_with("textures/atlas/") {
            return Err(format!("the {rest} atlas isn't available"));
        }
        Ok(Self::Resource(format!("assets/{ns}/{rest}")))
    }

    fn label(&self) -> &str {
        match self {
            Self::Pack(p) | Self::Resource(p) => p,
            Self::BlockAtlas => "block atlas",
        }
    }
}

/// One custom-texture line: where it applies, which sampler it replaces, which data.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct CustomTextureSpec {
    /// `None`: every program (`customTexture.<name>`, `texture.noise`).
    pub stage: Option<TextureStage>,
    /// The sampler name (`colortex3`, `gaux4`, `noisetex`, `cloudWaterTex`).
    pub name: String,
    /// Where the data is.
    pub origin: Origin,
    /// The file's layout for a raw texture; `None` for a PNG.
    pub raw: Option<RawSpec>,
}

impl CustomTextureSpec {
    /// Whether a program of `role` sampling `sampler` gets this texture. Buffer names match
    /// by buffer (`gaux4` = `colortex7`).
    pub(super) fn applies(&self, role: &str, sampler: &str) -> bool {
        if self.stage.is_some_and(|s| s != TextureStage::of_role(role)) {
            return false;
        }
        match (buffer_index(&self.name), buffer_index(sampler)) {
            (Some(a), Some(b)) => a == b,
            _ => self.name == sampler,
        }
    }
}

/// The custom-texture lines of a pack that parse; the others are logged.
pub(super) fn parse(props: &ShaderProperties, features: wgpu::Features) -> Vec<CustomTextureSpec> {
    let mut specs = Vec::new();
    let mut push = |stage, name: &str, value: &str, key: &str| {
        let value = value.trim();
        let raw = if value.contains(char::is_whitespace) {
            match raw::parse(value, features) {
                Ok(r) => Some(r),
                Err(e) => {
                    log::warn!("{key}: {e}");
                    return;
                }
            }
        } else {
            None
        };
        let path = raw.as_ref().map_or(value, |r| r.path.as_str());
        match Origin::parse(path) {
            Ok(Origin::BlockAtlas) if raw.is_some() => {
                log::warn!("{key}: the block atlas can't be a raw texture");
            }
            Ok(origin) => specs.push(CustomTextureSpec {
                stage,
                name: name.to_string(),
                origin,
                raw,
            }),
            Err(e) => log::warn!("{key}: {e}"),
        }
    };
    for (key, value) in props.with_prefix("texture.") {
        let full = format!("texture.{key}");
        if key == "noise" {
            push(None, "noisetex", value, &full);
            continue;
        }
        let Some((stage, name)) = key.split_once('.') else {
            log::warn!("{full}: needs a stage and a sampler name");
            continue;
        };
        let stage = match stage {
            "gbuffers" => TextureStage::Gbuffers,
            "setup" => TextureStage::Setup,
            "begin" => TextureStage::Begin,
            "shadowcomp" => TextureStage::ShadowComp,
            "prepare" => TextureStage::Prepare,
            "deferred" => TextureStage::Deferred,
            "composite" => TextureStage::Composite,
            other => {
                log::warn!("{full}: unknown stage {other}");
                continue;
            }
        };
        // Iris keeps the sampler name up to its first dot: Photon's
        // `texture.deferred.colortex6.1` is `colortex6` (M24 task 1).
        let name = name.split('.').next().unwrap_or(name);
        push(Some(stage), name, value, &full);
    }
    for (name, value) in props.with_prefix("customTexture.") {
        push(None, name, value, &format!("customTexture.{name}"));
    }
    specs
}

/// How a custom texture is sampled, from its `<file>.mcmeta` (`texture.blur`,
/// `texture.clamp`; Iris's default without one: nearest, repeating).
pub(super) fn sampler_kind(mcmeta: Option<&[u8]>) -> SamplerKind {
    let flags = mcmeta
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(b).ok())
        .and_then(|v| v.get("texture").cloned());
    let flag = |name: &str| {
        flags
            .as_ref()
            .and_then(|t| t.get(name))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    };
    match (flag("blur"), flag("clamp")) {
        (true, true) => SamplerKind::LinearClamp,
        (true, false) => SamplerKind::LinearRepeat,
        (false, true) => SamplerKind::NearestClamp,
        (false, false) => SamplerKind::NearestRepeat,
    }
}

/// The first frame of an animated texture (`.mcmeta` with `animation`): the given
/// `width`/`height`, else a square as wide as the image. `None` when not animated.
pub(super) fn first_frame(mcmeta: Option<&[u8]>, size: (u32, u32)) -> Option<(u32, u32)> {
    let v = serde_json::from_slice::<serde_json::Value>(mcmeta?).ok()?;
    let anim = v.get("animation")?;
    let dim = |k: &str| {
        anim.get(k)
            .and_then(serde_json::Value::as_u64)
            .map(|n| n as u32)
    };
    let side = size.0.min(size.1);
    let (w, h) = match (dim("width"), dim("height")) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, size.1.min(w)),
        (None, Some(h)) => (side, h),
        (None, None) => (side, side),
    };
    Some((w.clamp(1, size.0), h.clamp(1, size.1)))
}

/// A loaded custom texture.
#[derive(Debug)]
pub(super) struct CustomTexture {
    /// Where it applies.
    pub spec: CustomTextureSpec,
    /// How it's sampled (the atlas sampler for the block atlas).
    pub kind: SamplerKind,
    /// The image; `None` for the block atlas (bound from the engine's resources).
    pub tex: Option<Tex>,
}

/// Every custom texture of a pack that loads.
#[derive(Debug, Default)]
pub(super) struct CustomTextures(pub Vec<CustomTexture>);

impl CustomTextures {
    /// Loads the pack's custom textures; resource locations from `assets` (none without a
    /// world). Files that are missing or don't decode are logged and skipped, so their
    /// samplers keep their usual source.
    pub(super) fn load(gpu: &GpuContext, pack: &ShaderPack, assets: Option<&AssetStack>) -> Self {
        let mut out = Vec::new();
        for spec in parse(pack.properties(), gpu.device.features()) {
            if spec.origin == Origin::BlockAtlas {
                out.push(CustomTexture {
                    spec,
                    kind: SamplerKind::Atlas,
                    tex: None,
                });
                continue;
            }
            let read = |path: &str| -> Option<Vec<u8>> {
                match &spec.origin {
                    Origin::Pack(_) => pack.file(path).map(<[u8]>::to_vec),
                    _ => assets?.read(path).ok(),
                }
            };
            if matches!(spec.origin, Origin::Resource(_)) && assets.is_none() {
                log::info!(
                    "custom texture {}: {} waits for a world's assets",
                    spec.name,
                    spec.origin.label()
                );
                continue;
            }
            if let Some((tex, kind)) = load_one(gpu, &spec, read) {
                out.push(CustomTexture {
                    spec,
                    kind,
                    tex: Some(tex),
                });
            }
        }
        Self(out)
    }

    /// Reads the resource-location textures again from `assets` (another world's jar and
    /// resource packs). A texture that no longer loads, or loads with another format or
    /// dimension, keeps its old texels.
    pub(super) fn reload_resources(&mut self, gpu: &GpuContext, assets: &AssetStack) {
        for c in &mut self.0 {
            let (Origin::Resource(_), Some(old)) = (&c.spec.origin, &c.tex) else {
                continue;
            };
            let Some((tex, kind)) = load_one(gpu, &c.spec, |p| assets.read(p).ok()) else {
                continue;
            };
            let same = tex.texture.format() == old.texture.format()
                && tex.texture.dimension() == old.texture.dimension();
            if same {
                (c.tex, c.kind) = (Some(tex), kind);
            } else {
                log::warn!(
                    "custom texture {}: {} changed format; the pack must be built again",
                    c.spec.name,
                    c.spec.origin.label()
                );
            }
        }
    }

    /// The custom texture a sampler of a program gets, if any (the first matching line).
    pub(super) fn find(&self, role: &str, sampler: &str, ty: &str) -> Option<usize> {
        // A raw texture replaces only a sampler of its own dimension, as Iris keys raw
        // textures by sampler name and type (M24 task 1: Photon binds 3D noise as
        // `colortex6` for the programs that declare `sampler3D colortex6`, and the others
        // keep the buffer).
        let declared = sampler_dimension(ty);
        self.0.iter().position(|c| {
            c.spec.applies(role, sampler)
                && c.spec.raw.as_ref().is_none_or(|r| r.dimension == declared)
        })
    }
}

/// The dimension of a declared sampler type (`sampler3D`, `usampler1D`, `sampler2DShadow`).
fn sampler_dimension(ty: &str) -> wgpu::TextureDimension {
    if ty.contains("1D") {
        wgpu::TextureDimension::D1
    } else if ty.contains("3D") {
        wgpu::TextureDimension::D3
    } else {
        wgpu::TextureDimension::D2
    }
}

/// Reads and decodes one texture with `read` (a path → its bytes): the texture and how it's
/// sampled. Logs and returns `None` when it can't.
fn load_one(
    gpu: &GpuContext,
    spec: &CustomTextureSpec,
    read: impl Fn(&str) -> Option<Vec<u8>>,
) -> Option<(Tex, SamplerKind)> {
    let path = spec.origin.label();
    let Some(bytes) = read(path) else {
        log::warn!("custom texture {}: {path} is missing", spec.name);
        return None;
    };
    let mcmeta = read(&format!("{path}.mcmeta"));
    let mut kind = sampler_kind(mcmeta.as_deref());
    let tex = match &spec.raw {
        Some(r) => {
            let (texels, bpp, long) = match raw::decode(r, &bytes) {
                Ok(t) => t,
                Err(e) => {
                    log::warn!("custom texture {} ({path}): {e}", spec.name);
                    return None;
                }
            };
            if long {
                log::warn!(
                    "custom texture {} ({path}): longer than its size; the rest is unused",
                    spec.name
                );
            }
            texture_with(gpu, path, r.format, r.dimension, r.size, &texels, bpp)
        }
        None => {
            let mut img = match image::load_from_memory(&bytes) {
                Ok(img) => img.to_rgba8(),
                Err(e) => {
                    log::warn!("custom texture {} ({path}): {e}", spec.name);
                    return None;
                }
            };
            if let Some((w, h)) = first_frame(mcmeta.as_deref(), img.dimensions()) {
                img = image::imageops::crop_imm(&img, 0, 0, w, h).to_image();
            }
            let (w, h) = img.dimensions();
            texture_with(
                gpu,
                path,
                wgpu::TextureFormat::Rgba8Unorm,
                wgpu::TextureDimension::D2,
                [w, h, 1],
                img.as_raw(),
                4,
            )
        }
    };
    // Unfilterable formats (integer, 32-bit float without the feature) sample nearest.
    let filterable = matches!(
        tex.texture
            .format()
            .sample_type(None, Some(gpu.device.features())),
        Some(wgpu::TextureSampleType::Float { filterable: true })
    );
    if !filterable {
        kind = match kind {
            SamplerKind::LinearClamp => SamplerKind::NearestClamp,
            SamplerKind::LinearRepeat => SamplerKind::NearestRepeat,
            k => k,
        };
    }
    Some((tex, kind))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpp::Defines;

    fn props(text: &str) -> ShaderProperties {
        ShaderProperties::parse(text, &mut Defines::default())
    }

    #[test]
    fn lines_are_parsed_and_unsupported_ones_dropped() {
        let specs = parse(
            &props(
                "texture.noise=tex/noise.png\n\
                 texture.deferred.colortex3=/lib/clouds.png\n\
                 texture.gbuffers.gaux4=lib/clouds.png\n\
                 texture.composite.colortex7 = tex/dirt.png\n\
                 texture.begin.colortex1=a.png\n\
                 texture.bogus.colortex1=a.png\n\
                 texture.prepare.colortex2=minecraft:textures/atlas/blocks.png\n\
                 texture.prepare.colortex4=minecraft:textures/atlas/particles.png\n\
                 texture.prepare.colortex5=lut.dat TEXTURE_3D RGB8 32 32 32 RGB UNSIGNED_BYTE\n\
                 texture.prepare.colortex6=lut.dat TEXTURE_3D RGB8 32 32 RGB UNSIGNED_BYTE\n\
                 texture.shadowcomp.colortex8=mymod:textures/glow.png\n\
                 customTexture.cloudWaterTex=lib/clouds.png\n",
            ),
            wgpu::Features::empty(),
        );
        let names: Vec<(Option<TextureStage>, &str, &str, bool)> = specs
            .iter()
            .map(|s| (s.stage, s.name.as_str(), s.origin.label(), s.raw.is_some()))
            .collect();
        assert_eq!(
            names,
            [
                (None, "noisetex", "tex/noise.png", false),
                (
                    Some(TextureStage::Deferred),
                    "colortex3",
                    "lib/clouds.png",
                    false
                ),
                (
                    Some(TextureStage::Gbuffers),
                    "gaux4",
                    "lib/clouds.png",
                    false
                ),
                (
                    Some(TextureStage::Composite),
                    "colortex7",
                    "tex/dirt.png",
                    false
                ),
                (Some(TextureStage::Begin), "colortex1", "a.png", false),
                (
                    Some(TextureStage::Prepare),
                    "colortex2",
                    "block atlas",
                    false
                ),
                (Some(TextureStage::Prepare), "colortex5", "lut.dat", true),
                (
                    Some(TextureStage::ShadowComp),
                    "colortex8",
                    "assets/mymod/textures/glow.png",
                    false
                ),
                (None, "cloudWaterTex", "lib/clouds.png", false),
            ]
        );
    }

    /// M24 task 1 (Photon): the key's sampler stops at its first dot, and a raw texture
    /// replaces only samplers of its dimension.
    #[test]
    fn raw_textures_match_the_declared_dimension() {
        let specs = parse(
            &props(
                "texture.deferred.colortex6.1 = noise.dat TEXTURE_3D R8 4 4 4 RED UNSIGNED_BYTE\n\
                 texture.deferred.colortex13 = galaxy.png\n",
            ),
            wgpu::Features::empty(),
        );
        assert_eq!(specs[0].name, "colortex6");
        let customs = CustomTextures(
            specs
                .into_iter()
                .map(|spec| CustomTexture {
                    spec,
                    kind: SamplerKind::NearestRepeat,
                    tex: None,
                })
                .collect(),
        );
        assert_eq!(customs.find("deferred", "colortex6", "sampler3D"), Some(0));
        assert_eq!(customs.find("deferred", "colortex6", "sampler2D"), None);
        assert_eq!(customs.find("composite", "colortex6", "sampler3D"), None);
        // A PNG has no type to match: any sampler of its name.
        assert_eq!(customs.find("deferred", "colortex13", "sampler2D"), Some(1));
    }

    #[test]
    fn animated_textures_keep_their_first_frame() {
        let m = |s: &str| first_frame(Some(s.as_bytes()), (16, 64));
        assert_eq!(m(r#"{"animation": {}}"#), Some((16, 16)));
        assert_eq!(m(r#"{"animation": {"height": 8}}"#), Some((16, 8)));
        assert_eq!(
            m(r#"{"animation": {"width": 8, "height": 4}}"#),
            Some((8, 4))
        );
        assert_eq!(m(r#"{"texture": {"blur": true}}"#), None);
        assert_eq!(first_frame(None, (16, 64)), None);
    }

    #[test]
    fn specs_apply_by_stage_and_buffer() {
        let spec = |stage, name: &str| CustomTextureSpec {
            stage,
            name: name.into(),
            origin: Origin::Pack("x.png".into()),
            raw: None,
        };
        let gaux4 = spec(Some(TextureStage::Gbuffers), "gaux4");
        assert!(gaux4.applies("water", "colortex7"), "gaux4 = colortex7");
        assert!(
            gaux4.applies("shadow_solid", "gaux4"),
            "gbuffers covers shadow"
        );
        assert!(gaux4.applies("sky", "gaux4"));
        assert!(!gaux4.applies("composite", "colortex7"));
        let c3 = spec(Some(TextureStage::Deferred), "colortex3");
        assert!(c3.applies("deferred", "colortex3"));
        assert!(!c3.applies("composite", "colortex3"));
        let dirt = spec(Some(TextureStage::Composite), "colortex7");
        assert!(dirt.applies("final", "colortex7"), "composite covers final");
        let any = spec(None, "cloudWaterTex");
        assert!(any.applies("solid", "cloudWaterTex") && any.applies("final", "cloudWaterTex"));
        assert!(!any.applies("solid", "colortex7"));
        let begin = spec(Some(TextureStage::Begin), "colortex1");
        assert!(begin.applies("begin", "colortex1") && !begin.applies("solid", "colortex1"));
        let gb = spec(Some(TextureStage::Gbuffers), "colortex4");
        assert!(!gb.applies("setup", "colortex4") && !gb.applies("shadowcomp", "colortex4"));
        assert!(
            dirt.applies("final_compute", "colortex7"),
            "final's computes are composite"
        );
    }

    #[test]
    fn mcmeta_picks_the_sampler() {
        assert_eq!(sampler_kind(None), SamplerKind::NearestRepeat);
        let m = |s: &str| sampler_kind(Some(s.as_bytes()));
        assert_eq!(
            m(r#"{"texture": {"blur": true, "clamp": false}}"#),
            SamplerKind::LinearRepeat
        );
        assert_eq!(
            m(r#"{"texture": {"blur": true, "clamp": true}}"#),
            SamplerKind::LinearClamp
        );
        assert_eq!(
            m(r#"{"texture": {"clamp": true}}"#),
            SamplerKind::NearestClamp
        );
        assert_eq!(
            m(r#"{"other": {"blur": true}}"#),
            SamplerKind::NearestRepeat
        );
        assert_eq!(m("not json"), SamplerKind::NearestRepeat);
    }
}
