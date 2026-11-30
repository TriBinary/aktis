//! Custom textures from `shaders.properties` (M6 task 6): `texture.<stage>.<name>`,
//! `customTexture.<name>` and `texture.noise`, PNG paths only. Iris (LGPL-3.0) is the
//! behavioural reference; no code copied.

use aktis_render::GpuContext;

use super::SamplerKind;
use super::resources::{Tex, texture_from_texels};
use super::targets::buffer_index;
use crate::pack::ShaderPack;
use crate::properties::ShaderProperties;

/// The program group a `texture.<stage>.<name>` line applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TextureStage {
    /// `gbuffers`: every gbuffers program, the sky and the shadow programs (as Iris).
    Gbuffers,
    /// `prepare` passes.
    Prepare,
    /// `deferred` passes.
    Deferred,
    /// `composite` passes and `final` (as Iris).
    Composite,
}

impl TextureStage {
    /// The stage a program role belongs to.
    pub(super) fn of_role(role: &str) -> Self {
        match role {
            "prepare" => Self::Prepare,
            "deferred" => Self::Deferred,
            "composite" | "final" => Self::Composite,
            _ => Self::Gbuffers,
        }
    }
}

/// One custom-texture line: where it applies, which sampler it replaces, which file.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct CustomTextureSpec {
    /// `None`: every program (`customTexture.<name>`, `texture.noise`).
    pub stage: Option<TextureStage>,
    /// The sampler name (`colortex3`, `gaux4`, `noisetex`, `cloudWaterTex`).
    pub name: String,
    /// The file below `shaders/`.
    pub path: String,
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

/// The supported custom-texture lines of a pack; the others are logged.
pub(super) fn parse(props: &ShaderProperties) -> Vec<CustomTextureSpec> {
    let mut specs = Vec::new();
    let mut push = |stage, name: &str, value: &str, key: &str| {
        let path = value.trim();
        if path.contains(char::is_whitespace) {
            log::warn!("{key}: raw textures aren't supported ({path})");
        } else if path.contains(':') {
            log::warn!("{key}: resource-location textures aren't supported ({path})");
        } else {
            specs.push(CustomTextureSpec {
                stage,
                name: name.to_string(),
                path: path.trim_start_matches('/').to_string(),
            });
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
            "prepare" => TextureStage::Prepare,
            "deferred" => TextureStage::Deferred,
            "composite" => TextureStage::Composite,
            "begin" | "setup" | "shadowcomp" => {
                log::info!("{full}: Aktis doesn't run {stage} passes; ignored");
                continue;
            }
            other => {
                log::warn!("{full}: unknown stage {other}");
                continue;
            }
        };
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

/// A loaded custom texture.
#[derive(Debug)]
pub(super) struct CustomTexture {
    /// Where it applies.
    pub spec: CustomTextureSpec,
    /// How it's sampled.
    pub kind: SamplerKind,
    /// The image (RGBA8, one mip).
    pub tex: Tex,
}

/// Every custom texture of a pack that loads.
#[derive(Debug, Default)]
pub(super) struct CustomTextures(pub Vec<CustomTexture>);

impl CustomTextures {
    /// Loads the pack's custom textures (files that are missing or don't decode are
    /// logged and skipped).
    pub(super) fn load(gpu: &GpuContext, pack: &ShaderPack) -> Self {
        let mut out = Vec::new();
        for spec in parse(pack.properties()) {
            let Some(bytes) = pack.file(&spec.path) else {
                log::warn!("custom texture {}: {} is missing", spec.name, spec.path);
                continue;
            };
            let img = match image::load_from_memory(bytes) {
                Ok(img) => img.to_rgba8(),
                Err(e) => {
                    log::warn!("custom texture {} ({}): {e}", spec.name, spec.path);
                    continue;
                }
            };
            let (w, h) = img.dimensions();
            let kind = sampler_kind(pack.file(&format!("{}.mcmeta", spec.path)));
            let tex = texture_from_texels(
                gpu,
                &spec.path,
                wgpu::TextureFormat::Rgba8Unorm,
                (w, h),
                img.as_raw(),
            );
            out.push(CustomTexture { spec, kind, tex });
        }
        Self(out)
    }

    /// The custom texture a sampler of a program gets, if any (the first matching line).
    pub(super) fn find(&self, role: &str, sampler: &str) -> Option<usize> {
        self.0.iter().position(|c| c.spec.applies(role, sampler))
    }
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
        let specs = parse(&props(
            "texture.noise=tex/noise.png\n\
             texture.deferred.colortex3=/lib/clouds.png\n\
             texture.gbuffers.gaux4=lib/clouds.png\n\
             texture.composite.colortex7 = tex/dirt.png\n\
             texture.begin.colortex1=a.png\n\
             texture.bogus.colortex1=a.png\n\
             texture.prepare.colortex2=minecraft:textures/atlas/blocks.png\n\
             texture.prepare.colortex5=lut.dat TEXTURE_3D RGB8 32 32 32 RGB UNSIGNED_BYTE\n\
             customTexture.cloudWaterTex=lib/clouds.png\n",
        ));
        let names: Vec<(Option<TextureStage>, &str, &str)> = specs
            .iter()
            .map(|s| (s.stage, s.name.as_str(), s.path.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                (None, "noisetex", "tex/noise.png"),
                (Some(TextureStage::Deferred), "colortex3", "lib/clouds.png"),
                (Some(TextureStage::Gbuffers), "gaux4", "lib/clouds.png"),
                (Some(TextureStage::Composite), "colortex7", "tex/dirt.png"),
                (None, "cloudWaterTex", "lib/clouds.png"),
            ]
        );
    }

    #[test]
    fn specs_apply_by_stage_and_buffer() {
        let spec = |stage, name: &str| CustomTextureSpec {
            stage,
            name: name.into(),
            path: "x.png".into(),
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
