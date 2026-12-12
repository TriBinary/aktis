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
//! [`ShaderPack::set_option_values`] applies option values and [`ShaderPack::menu`] gives
//! the option [`menu`] (M19 task 1).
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
//!
//! In the app (M5 task 10): [`ShaderPackEngine`] wraps a built renderer as a
//! [`aktis_render::RenderEngine`] with a warm-up for still views.

pub mod atlas;
pub mod block_ids;
pub mod clouds;
pub mod compile;
mod cpp;
pub mod engine;
pub mod geometry;
pub mod macros;
pub mod menu;
pub mod options;
pub mod pack;
pub mod programs;
pub mod properties;
pub mod runner;
pub mod sky;
pub mod uniforms;
pub mod weather;

pub use compile::{CompileError, CompiledProgram, ProgramCompiler, ProgramOptions};
pub use cpp::Defines;
pub use macros::Environment;
pub use options::OptionValues;

/// Device features the shader-pack engine uses when the adapter has them (M19 task 2):
/// adapter-specific format features (more storage-image formats, read-write images) and
/// `clear_texture` (custom images with `clear = true`; without it they are made again).
pub const OPTIONAL_FEATURES: wgpu::Features =
    wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES.union(wgpu::Features::CLEAR_TEXTURE);
pub use pack::{PackError, ShaderPack};

pub use engine::ShaderPackEngine;
pub use pack::find_packs;
