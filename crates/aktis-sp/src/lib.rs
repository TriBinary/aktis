//! Aktis shader-pack engine.
//!
//! Re-creates the OptiFine/Iris rendering pipeline so that existing shader packs
//! (BSL, Complementary, …) can render Aktis scenes. Pack GLSL is preprocessed,
//! patched, compiled to SPIR-V and translated to the native backend
//! (see `docs/subsystems/shader-packs.md`).
//!
//! Loading a pack (M5 task 2): [`ShaderPack::open`] reads a `.zip` or folder, maps
//! dimensions to folders, discovers [`options`], preprocesses and parses
//! [`properties`], and lists each dimension's [`programs`] with their fallbacks.
//!
//! Compiling (M5 task 3): [`ProgramCompiler::compile`] turns a program into validated naga
//! modules plus the [`compile::ProgramLayout`] its stages share (see [`compile`]).
//!
//! Geometry (M5 task 5): [`atlas::Atlas`] lays the block textures out as a 2D atlas,
//! [`block_ids::BlockIdMap`] reads `block.properties`, and [`geometry::build`] turns the
//! meshed world into [`geometry::PackVertex`] buffers.
//!
//! Uniforms (M5 task 6): [`uniforms::frame`] computes the built-ins from the scene,
//! [`uniforms::CustomUniforms`] evaluates `shaders.properties` expressions, and
//! [`uniforms::write_block`] fills a program's uniform block.
//!
//! Running (M5 task 7): [`runner::ShaderPackRenderer`] builds every program's pipeline and
//! renders frames in Iris's order.

use std::path::PathBuf;

pub mod atlas;
pub mod block_ids;
pub mod compile;
mod cpp;
pub mod geometry;
pub mod macros;
pub mod options;
pub mod pack;
pub mod programs;
pub mod properties;
pub mod runner;
pub mod sky;
pub mod uniforms;

pub use compile::{CompileError, CompiledProgram, ProgramCompiler, ProgramOptions};
pub use cpp::Defines;
pub use macros::Environment;
pub use pack::{PackError, ShaderPack};

use aktis_render::{FrameInput, GpuContext, RenderEngine, RenderError};

/// A shader pack chosen by the user (a `.zip` or a folder containing `shaders/`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShaderPackSource {
    /// Path to the pack.
    pub path: PathBuf,
}

/// The shader-pack engine.
#[derive(Debug, Default)]
pub struct ShaderPackEngine {
    /// The active pack, if any.
    pub pack: Option<ShaderPackSource>,
}

impl RenderEngine for ShaderPackEngine {
    fn name(&self) -> &'static str {
        "Shader Pack"
    }

    fn render(&mut self, _gpu: &GpuContext, _input: &FrameInput<'_>) -> Result<(), RenderError> {
        if self.pack.is_none() {
            return Err(RenderError::MissingInput("no shader pack selected"));
        }
        Err(RenderError::NotImplemented(
            "shader-pack engine (milestone M5)",
        ))
    }
}
