//! Uniform values for shader packs (M5 task 6).
//!
//! ```text
//! frame(&FrameInputs) → Uniforms        built-ins for this frame (camera, sun, time, …)
//! CustomUniforms::evaluate(&mut u)       shaders.properties uniform.* / variable.*
//! u.with_draw(DrawKind::Terrain{…})      per-draw matrices (gl_ModelViewMatrix, …)
//! write_block(&layout, &u) → BlockData   std140 bytes for one program's block
//! ```
//!
//! Names, meanings and Aktis's values are listed in `docs/subsystems/shader-packs.md` →
//! "Uniforms". Iris is the behavioural reference (no code copied).

mod block;
mod custom;
mod frame;

pub use block::{BlockData, write_block};
pub use custom::{CustomError, CustomUniforms};
pub use frame::{
    BIOMES, CameraBiome, DH_NEAR, DrawKind, FRAME_TIME_WRAP, FrameInputs, dh_far_plane, frame,
};

use std::collections::BTreeMap;

use glam::{IVec2, IVec3, Mat3, Mat4, Vec2, Vec3, Vec4};

/// A uniform value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// `float`
    Float(f32),
    /// `int`
    Int(i32),
    /// `bool`
    Bool(bool),
    /// `vec2`
    Vec2(Vec2),
    /// `vec3`
    Vec3(Vec3),
    /// `vec4`
    Vec4(Vec4),
    /// `ivec2`
    IVec2(IVec2),
    /// `ivec3`
    IVec3(IVec3),
    /// `mat3`
    Mat3(Mat3),
    /// `mat4`
    Mat4(Mat4),
    /// `mat4[n]`
    Mat4Array(Vec<Mat4>),
}

impl Value {
    /// The value as up to four floats (scalars and vectors; booleans are 0/1), `None` for
    /// matrices.
    pub fn components(&self) -> Option<Vec<f32>> {
        Some(match self {
            Value::Float(v) => vec![*v],
            Value::Int(v) => vec![*v as f32],
            Value::Bool(v) => vec![f32::from(u8::from(*v))],
            Value::Vec2(v) => v.to_array().to_vec(),
            Value::Vec3(v) => v.to_array().to_vec(),
            Value::Vec4(v) => v.to_array().to_vec(),
            Value::IVec2(v) => v.as_vec2().to_array().to_vec(),
            Value::IVec3(v) => v.as_vec3().to_array().to_vec(),
            Value::Mat3(_) | Value::Mat4(_) | Value::Mat4Array(_) => return None,
        })
    }
}

/// Named uniform values (built-ins, custom uniforms, per-draw matrices).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Uniforms {
    values: BTreeMap<String, Value>,
}

impl Uniforms {
    /// Sets a value.
    pub fn set(&mut self, name: impl Into<String>, value: Value) {
        self.values.insert(name.into(), value);
    }

    /// A value by name.
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.values.get(name)
    }

    /// A float, int or bool value as `f32`.
    pub fn float(&self, name: &str) -> Option<f32> {
        self.get(name)?
            .components()
            .filter(|c| c.len() == 1)
            .map(|c| c[0])
    }

    /// Every (name, value).
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.values.iter().map(|(k, v)| (k.as_str(), v))
    }

    /// These values plus the per-draw matrices of `kind` (see [`DrawKind`]).
    pub fn with_draw(&self, kind: DrawKind) -> Uniforms {
        let mut out = self.clone();
        frame::draw_matrices(&mut out, kind);
        out
    }
}
