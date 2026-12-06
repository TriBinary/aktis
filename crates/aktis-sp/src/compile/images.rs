//! Storage images and compute dispatch sizes (M19 task 2, ADR 0042).
//!
//! - An image's access is narrowed to what the stage does with it ([`narrow_image_access`]):
//!   GLSL images declared without `readonly`/`writeonly` arrive read-write, which wgpu
//!   allows only for a few formats; most packs only write (or only read) a given image.
//! - [`set_image_format`] makes a stage's declared image format match the texture bound
//!   to it (an `RGBA16` buffer stored as `Rgba16Float`, …).
//! - [`WorkGroups`] are a compute program's `workGroups` / `workGroupsRender` consts.

use naga::{Expression, Handle, ImageClass, Statement, StorageAccess, TypeInner};

use super::CompiledProgram;

/// How many work groups a compute program dispatches.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WorkGroups {
    /// `const ivec3 workGroups`: this many groups, whatever the size.
    Fixed([u32; 3]),
    /// `const vec2 workGroupsRender` (default 1, 1): enough groups to cover the render size
    /// (or the shadow map in `shadowcomp`) scaled by these factors.
    Relative([f32; 2]),
}

impl WorkGroups {
    /// The groups to dispatch over a target of `size` with `local` invocations per group:
    /// `ceil(ceil(size × scale) / local)` per axis for relative counts, as Iris computes
    /// them; at least one group per axis.
    pub fn groups(self, size: (u32, u32), local: [u32; 3]) -> [u32; 3] {
        match self {
            WorkGroups::Fixed(g) => g.map(|n| n.max(1)),
            WorkGroups::Relative([sx, sy]) => {
                let axis = |n: u32, s: f32, l: u32| {
                    let covered = (n as f32 * s).ceil().max(1.0) as u32;
                    covered.div_ceil(l.max(1)).max(1)
                };
                [axis(size.0, sx, local[0]), axis(size.1, sy, local[1]), 1]
            }
        }
    }
}

/// Numbers in a GLSL constructor or literal: `ivec3(4, 4, 1)` → 4, 4, 1; `vec2(0.5)` → 0.5.
fn numbers(text: &str) -> Vec<f64> {
    let inner = match (text.find('('), text.rfind(')')) {
        (Some(a), Some(b)) if a < b => &text[a + 1..b],
        _ => text,
    };
    inner
        .split(',')
        .filter_map(|n| {
            n.trim()
                .trim_end_matches(['f', 'F', 'u', 'U'])
                .parse::<f64>()
                .ok()
        })
        .collect()
}

/// Statements of a block and every nested block.
fn walk(block: &naga::Block, f: &mut impl FnMut(&Statement)) {
    for s in block.iter() {
        f(s);
        match s {
            Statement::Block(b) => walk(b, f),
            Statement::If { accept, reject, .. } => {
                walk(accept, f);
                walk(reject, f);
            }
            Statement::Switch { cases, .. } => {
                for c in cases {
                    walk(&c.body, f);
                }
            }
            Statement::Loop {
                body, continuing, ..
            } => {
                walk(body, f);
                walk(continuing, f);
            }
            _ => {}
        }
    }
}

/// Narrows each storage image's access to what the module does with it: loads → `LOAD`,
/// stores → `STORE`, atomics → all three. An image only queried for its size keeps
/// `LOAD`. A module that passes images to its own functions is left as declared (the
/// uses can't be told apart there). Returns whether a type changed.
pub fn narrow_image_access(module: &mut naga::Module) -> bool {
    use std::collections::BTreeMap;
    let mut used: BTreeMap<Handle<naga::GlobalVariable>, StorageAccess> = BTreeMap::new();
    let mut opaque = false;
    let functions: Vec<&naga::Function> = module
        .functions
        .iter()
        .map(|(_, f)| f)
        .chain(module.entry_points.iter().map(|e| &e.function))
        .collect();
    for f in functions {
        let mut mark = |image: Handle<Expression>, access: StorageAccess| match f.expressions[image]
        {
            Expression::GlobalVariable(g) => *used.entry(g).or_default() |= access,
            _ => opaque = true,
        };
        for (_, e) in f.expressions.iter() {
            match e {
                Expression::ImageLoad { image, .. } => mark(*image, StorageAccess::LOAD),
                Expression::ImageQuery { image, .. } => mark(*image, StorageAccess::empty()),
                _ => {}
            }
        }
        walk(&f.body, &mut |s| match s {
            Statement::ImageStore { image, .. } => mark(*image, StorageAccess::STORE),
            Statement::ImageAtomic { image, .. } => mark(
                *image,
                StorageAccess::LOAD | StorageAccess::STORE | StorageAccess::ATOMIC,
            ),
            _ => {}
        });
    }
    if opaque {
        return false;
    }
    let mut changed = false;
    for (g, mut access) in used {
        let ty = module.global_variables[g].ty;
        let inner = module.types[ty].inner.clone();
        let TypeInner::Image {
            dim,
            arrayed,
            class:
                ImageClass::Storage {
                    format,
                    access: declared,
                },
        } = inner
        else {
            continue;
        };
        if access.is_empty() {
            access = StorageAccess::LOAD;
        }
        let access = access & declared;
        if access == declared || access.is_empty() {
            continue;
        }
        let new = module.types.insert(
            naga::Type {
                name: module.types[ty].name.clone(),
                inner: TypeInner::Image {
                    dim,
                    arrayed,
                    class: ImageClass::Storage { format, access },
                },
            },
            naga::Span::UNDEFINED,
        );
        module.global_variables[g].ty = new;
        changed = true;
    }
    changed
}

/// A storage image as the program's stages declare it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageInfo {
    /// 1D, 2D or 3D.
    pub dim: naga::ImageDimension,
    /// Declared format (`layout(rgba8)`).
    pub format: naga::StorageFormat,
    /// What the stages do with it, together.
    pub access: StorageAccess,
}

fn image_type(
    module: &naga::Module,
    binding: u32,
) -> Option<(Handle<naga::GlobalVariable>, ImageInfo)> {
    module.global_variables.iter().find_map(|(h, g)| {
        if g.binding.as_ref()?.binding != binding {
            return None;
        }
        match module.types[g.ty].inner {
            TypeInner::Image {
                dim,
                class: ImageClass::Storage { format, access },
                ..
            } => Some((
                h,
                ImageInfo {
                    dim,
                    format,
                    access,
                },
            )),
            _ => None,
        }
    })
}

/// Changes the declared format of the storage image at `binding` in `module`.
pub fn set_image_format(module: &mut naga::Module, binding: u32, format: naga::StorageFormat) {
    let Some((g, info)) = image_type(module, binding) else {
        return;
    };
    if info.format == format {
        return;
    }
    let old = module.global_variables[g].ty;
    let TypeInner::Image { arrayed, .. } = module.types[old].inner else {
        return;
    };
    let new = module.types.insert(
        naga::Type {
            name: module.types[old].name.clone(),
            inner: TypeInner::Image {
                dim: info.dim,
                arrayed,
                class: ImageClass::Storage {
                    format,
                    access: info.access,
                },
            },
        },
        naga::Span::UNDEFINED,
    );
    module.global_variables[g].ty = new;
}

/// A sampled texture as the program's stages declare it (`usampler3D` → 3D, `Uint`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SampledInfo {
    /// 1D, 2D, 3D or cube.
    pub dim: naga::ImageDimension,
    /// Arrayed (`sampler2DArray`).
    pub arrayed: bool,
    /// `Float`, `Sint` or `Uint`; `None` for a depth (shadow) texture.
    pub kind: Option<naga::ScalarKind>,
}

impl CompiledProgram {
    /// The sampled texture at `binding` as the first stage that has it declares it.
    pub fn sampled(&self, binding: u32) -> Option<SampledInfo> {
        self.stages.iter().find_map(|s| {
            s.module.global_variables.iter().find_map(|(_, g)| {
                if g.binding.as_ref()?.binding != binding {
                    return None;
                }
                match s.module.types[g.ty].inner {
                    TypeInner::Image {
                        dim,
                        arrayed,
                        class: ImageClass::Sampled { kind, .. },
                    } => Some(SampledInfo {
                        dim,
                        arrayed,
                        kind: Some(kind),
                    }),
                    TypeInner::Image {
                        dim,
                        arrayed,
                        class: ImageClass::Depth { .. },
                    } => Some(SampledInfo {
                        dim,
                        arrayed,
                        kind: None,
                    }),
                    _ => None,
                }
            })
        })
    }

    /// The stages whose module has the storage image at `binding`, with the access each
    /// uses.
    pub fn image_stages(&self, binding: u32) -> Vec<(crate::programs::Stage, StorageAccess)> {
        self.stages
            .iter()
            .filter_map(|s| image_type(&s.module, binding).map(|(_, i)| (s.stage, i.access)))
            .collect()
    }

    /// The storage image at `binding` as the stages declare it (access joined across
    /// stages); `None` if no stage has one there.
    pub fn image(&self, binding: u32) -> Option<ImageInfo> {
        let mut out: Option<ImageInfo> = None;
        for s in &self.stages {
            if let Some((_, i)) = image_type(&s.module, binding) {
                match &mut out {
                    Some(o) => o.access |= i.access,
                    None => out = Some(i),
                }
            }
        }
        out
    }

    /// Makes every stage declare the image at `binding` with `format` (the bound texture's)
    /// and validates them again.
    pub fn set_image_format(
        &mut self,
        binding: u32,
        format: naga::StorageFormat,
    ) -> Result<(), super::CompileError> {
        for s in &mut self.stages {
            set_image_format(&mut s.module, binding, format);
            s.info =
                super::validate(&s.module, &s.glsl).map_err(|e| super::CompileError::Naga {
                    program: self.name.clone(),
                    path: s.path.clone(),
                    message: format!("after setting an image format: {e}"),
                })?;
        }
        Ok(())
    }

    /// `workGroups` / `workGroupsRender` (later declarations win; `workGroups` wins over
    /// `workGroupsRender`); relative 1 × 1 without either, as Iris.
    pub fn work_groups(&self) -> WorkGroups {
        if let Some(v) = self.const_value("workGroups") {
            let n = numbers(v);
            if n.len() == 3 {
                return WorkGroups::Fixed([n[0] as u32, n[1] as u32, n[2] as u32]);
            }
            log::warn!("{}: workGroups = {v} isn't an ivec3", self.name);
        }
        if let Some(v) = self.const_value("workGroupsRender") {
            match numbers(v).as_slice() {
                [s] => return WorkGroups::Relative([*s as f32; 2]),
                [x, y] => return WorkGroups::Relative([*x as f32, *y as f32]),
                _ => log::warn!("{}: workGroupsRender = {v} isn't a vec2", self.name),
            }
        }
        WorkGroups::Relative([1.0, 1.0])
    }

    /// The compute stage's `local_size_x/y/z` (1, 1, 1 for a program without one).
    pub fn workgroup_size(&self) -> [u32; 3] {
        self.stages
            .iter()
            .flat_map(|s| s.module.entry_points.iter())
            .find(|e| e.stage == naga::ShaderStage::Compute)
            .map_or([1, 1, 1], |e| e.workgroup_size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_counts() {
        let r = WorkGroups::Relative([1.0, 1.0]);
        assert_eq!(r.groups((1280, 720), [8, 8, 1]), [160, 90, 1]);
        assert_eq!(r.groups((1281, 721), [8, 8, 1]), [161, 91, 1]);
        let half = WorkGroups::Relative([0.5, 0.5]);
        assert_eq!(half.groups((101, 50), [8, 8, 1]), [7, 4, 1]);
        assert_eq!(r.groups((1, 1), [16, 16, 1]), [1, 1, 1], "setup's 1 × 1");
        assert_eq!(
            WorkGroups::Fixed([4, 0, 2]).groups((9, 9), [8, 8, 1]),
            [4, 1, 2]
        );
    }

    #[test]
    fn numbers_in_constructors() {
        assert_eq!(numbers("ivec3(4, 4, 1)"), [4.0, 4.0, 1.0]);
        assert_eq!(numbers("vec2(0.5)"), [0.5]);
        assert_eq!(numbers("vec2(0.5f, 1.0)"), [0.5, 1.0]);
        assert_eq!(numbers("2"), [2.0]);
    }
}
