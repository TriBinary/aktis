//! M8 benchmark (opt-in): time and memory of each stage of loading a big world, as the app
//! does it (read chunks, assets, mesh, quad grid, preview and path-tracer uploads, dropping
//! the CPU quad grid; then switching to a shader pack, which frees the other engines' data
//! and builds its geometry from the kept mesh, ADR 0051), then of freeing it again. Prints a table; asserts only
//! that the load works.
//!
//! ```sh
//! AKTIS_BENCH=1 AKTIS_TEST_CLIENT_JAR=… AKTIS_TEST_WORLD=… AKTIS_TEST_RADIUS=64 \
//! cargo test --release -p aktis-app m8_big_world -- --nocapture
//! ```
//!
//! Optional: `AKTIS_TEST_CENTER=x,z` (block position; default spawn), `AKTIS_TEST_RADIUS`
//! (default 8), `AKTIS_TEST_SHADERPACK` (also builds that pack's world geometry). On macOS
//! each row also shows the process footprint (`phys_footprint`, which includes GPU
//! buffers on Apple Silicon) and its peak, read with the system `footprint` tool.

use std::sync::Arc;
use std::time::Instant;

use aktis_assets::AssetStack;
use aktis_pt::PathTracer;
use aktis_pt::accel::QuadGrid;
use aktis_render::GpuContext;
use aktis_render::mesh::{MeshAssets, mesh_block_entities, mesh_entities, mesh_world};
use aktis_render::preview::PreviewRenderer;
use aktis_sp::engine::ShaderPackEngine;
use aktis_sp::sky::CelestialTextures;
use aktis_world::{Dimension, Selection, World};
use eframe::egui_wgpu::wgpu;
use glam::IVec3;

use crate::shader_pack::PackWorld;

/// The process's memory from macOS's `footprint` tool, in bytes; `None` elsewhere or if
/// the tool fails.
struct Footprint {
    /// `phys_footprint`: dirty memory, GPU buffers included on Apple Silicon.
    now: u64,
    /// `phys_footprint_peak`.
    peak: u64,
    /// Dirty bytes of the `Malloc …` categories (heap, freed memory the allocator kept).
    malloc: u64,
    /// Dirty bytes of the GPU categories (`IOAccelerator …` and `… (graphics)`: buffers and
    /// textures, mapped or not).
    gpu: u64,
    /// The largest other category: name and dirty bytes.
    other: (String, u64),
}

fn footprint() -> Option<Footprint> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let out = std::process::Command::new("footprint")
        .args(["-f", "bytes", "-p"])
        .arg(std::process::id().to_string())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let value = |key: &str| {
        text.lines()
            .find_map(|l| l.trim().strip_prefix(key))
            .and_then(|v| v.trim().trim_end_matches('B').trim().parse().ok())
    };
    // Category rows: "<dirty> B <clean> B <reclaimable> B <regions> <category>".
    let is_gpu = |name: &str| name.starts_with("IOAccelerator") || name.ends_with("(graphics)");
    let category = |pick: &dyn Fn(&str) -> bool| -> u64 {
        text.lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.split_whitespace().collect();
                (f.len() > 7 && pick(&f[7..].join(" ")))
                    .then(|| f[0].parse::<u64>().ok())
                    .flatten()
            })
            .sum()
    };
    let other = text
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let name = f.get(7..)?.join(" ");
            let dirty = f[0].parse::<u64>().ok()?;
            (!name.starts_with("Malloc") && !is_gpu(&name) && name != "TOTAL")
                .then_some((name, dirty))
        })
        .max_by_key(|(_, d)| *d)
        .unwrap_or_default();
    Some(Footprint {
        now: value("phys_footprint:")?,
        peak: value("phys_footprint_peak:")?,
        malloc: category(&|n| n.starts_with("Malloc")),
        gpu: category(&is_gpu),
        other,
    })
}

fn gpu() -> Option<GpuContext> {
    let instance = wgpu::Instance::default();
    let adapter =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
            .ok()?;
    eprintln!("adapter: {}", adapter.get_info().name);
    // Software adapters (WARP on Windows CI, llvmpipe) count as "no GPU": they are too
    // slow for these tests and WARP has crashed under them. `shaders_compile_on_any_adapter`
    // in `aktis-pt/tests/pt_gpu.rs` still compiles the shaders there.
    if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
        eprintln!("software adapter ({}); skipping", adapter.get_info().name);
        return None;
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("aktis m8 bench device"),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .ok()?;
    Some(GpuContext { device, queue })
}

fn mib(bytes: u64) -> f64 {
    bytes as f64 / 1_048_576.0
}

/// Rows of the result table.
#[derive(Default)]
struct Table {
    rows: Vec<String>,
    last: Option<u64>,
    started: Option<Instant>,
}

impl Table {
    fn start(&mut self) {
        self.started = Some(Instant::now());
    }

    /// Records a step: its time since [`Self::start`], the bytes of what it made (if any),
    /// and the footprint now.
    fn row(&mut self, gpu: &GpuContext, step: &str, bytes: Option<u64>) {
        let seconds = self.started.take().map(|t| t.elapsed().as_secs_f64());
        // Finish uploads and let wgpu free dropped resources before measuring: wgpu frees
        // them once a later submission has completed, and Metal returns the memory a moment
        // later, so submit, wait and pause a few times.
        for _ in 0..3 {
            let encoder = gpu.device.create_command_encoder(&Default::default());
            gpu.queue.submit([encoder.finish()]);
            let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let cells = match footprint() {
            Some(f) => {
                let delta = self
                    .last
                    .map_or(String::new(), |l| format!("{:+.0}", mib(f.now) - mib(l)));
                self.last = Some(f.now);
                format!(
                    "{:.0} | {delta} | {:.0} | {:.0} | {} {:.0} | {:.0}",
                    mib(f.now),
                    mib(f.malloc),
                    mib(f.gpu),
                    f.other.0,
                    mib(f.other.1),
                    mib(f.peak)
                )
            }
            None => "n/a | | n/a | n/a | n/a | n/a".into(),
        };
        self.rows.push(format!(
            "| {step} | {} | {} | {cells} |",
            seconds.map_or(String::new(), |s| format!("{s:.2}")),
            bytes.map_or(String::new(), |b| format!("{:.1}", mib(b))),
        ));
    }

    fn print(&self) {
        eprintln!(
            "\n| Step | Time (s) | Made (MiB) | Footprint (MiB) | Δ (MiB) | Malloc (MiB) | \
             GPU (MiB) | Largest other (MiB) | Peak (MiB) |"
        );
        eprintln!("|---|---|---|---|---|---|---|---|---|");
        for r in &self.rows {
            eprintln!("{r}");
        }
    }
}

#[test]
fn m8_big_world() {
    if std::env::var_os("AKTIS_BENCH").is_none() {
        eprintln!("AKTIS_BENCH not set; skipping");
        return;
    }
    let (Ok(jar), Ok(world_path)) = (
        std::env::var("AKTIS_TEST_CLIENT_JAR"),
        std::env::var("AKTIS_TEST_WORLD"),
    ) else {
        eprintln!("AKTIS_TEST_CLIENT_JAR / AKTIS_TEST_WORLD not set; skipping");
        return;
    };
    let radius: i32 = std::env::var("AKTIS_TEST_RADIUS")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(8);
    let center: Option<(i32, i32)> = std::env::var("AKTIS_TEST_CENTER").ok().map(|c| {
        let (x, z) = c.split_once(',').expect("AKTIS_TEST_CENTER = x,z");
        (x.trim().parse().unwrap(), z.trim().parse().unwrap())
    });
    let shaderpack = std::env::var_os("AKTIS_TEST_SHADERPACK").map(std::path::PathBuf::from);
    let Some(gpu) = gpu() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };

    let mut t = Table::default();
    t.row(&gpu, "Start (GPU device open)", None);

    // Chunks and entities, as `loader::read_blocks`.
    t.start();
    let world = World::open(std::path::Path::new(&world_path)).unwrap();
    let spawn = world.info().spawn.unwrap_or(IVec3::new(0, 64, 0));
    let centre = center.map_or(spawn, |(x, z)| IVec3::new(x, spawn.y, z));
    let selection = Selection::around(centre, radius, -64, 319);
    let (grid, stats) = world
        .load(Dimension::Overworld, &selection, |_, _| {})
        .unwrap();
    let entities = world
        .load_entities(Dimension::Overworld, &selection)
        .map(|(e, _)| e)
        .unwrap_or_default();
    let mut entities = entities;
    entities.extend(world.load_players(Dimension::Overworld, &selection));
    let entities = crate::world_look::WorldLook::default().shown(&entities);
    let chunks = stats.loaded;
    eprintln!(
        "radius {radius} around {centre}: {chunks} chunks loaded ({} missing, {} not full), \
         {} sections",
        stats.missing,
        stats.not_full,
        grid.section_count()
    );
    let grid_bytes = grid.heap_bytes();
    t.row(&gpu, "Chunks → block grid (+ light)", Some(grid_bytes));
    let grid = Arc::new(grid);

    t.start();
    let (stack, _) = AssetStack::open(std::path::Path::new(&jar), &[]).unwrap();
    let assets = MeshAssets::build_for_grid(
        &stack,
        &grid,
        &entities,
        &aktis_assets::Skins::new(),
        aktis_assets::DEFAULT_MAX_TEXTURE_SIZE,
    );
    let celestial = CelestialTextures::load(&stack);
    // Kept with the world, as the app keeps it for shader packs (M19 task 3).
    let stack = Arc::new(stack);
    let texture_bytes = assets.textures().bytes();
    t.row(&gpu, "Assets (texture array)", Some(texture_bytes));

    t.start();
    let mut mesh = mesh_world(&grid, &assets);
    mesh_entities(&entities, &assets, &mut mesh);
    mesh_block_entities(&grid, &assets, &mut mesh);
    let mesh_bytes = mesh.heap_bytes();
    let quads = mesh.stats.quads;
    t.row(&gpu, "Mesh (CPU)", Some(mesh_bytes));

    t.start();
    let quad_grid = QuadGrid::build(&mesh);
    let quad_grid_bytes = quad_grid.stats().bytes;
    t.row(&gpu, "Quad grid (CPU)", Some(quad_grid_bytes));

    t.start();
    let mut preview = PreviewRenderer::new(&gpu);
    preview
        .upload_world(&gpu, &mesh, assets.textures())
        .unwrap();
    let preview_bytes = preview.stats().gpu_bytes;
    t.row(&gpu, "Preview upload (GPU)", Some(preview_bytes));

    t.start();
    let mut pt = PathTracer::new(&gpu);
    pt.upload_world(&gpu, &quad_grid, mesh.origin, assets.textures())
        .unwrap();
    let pt_bytes = pt.stats().gpu_bytes;
    t.row(&gpu, "Path-tracer upload (GPU)", Some(pt_bytes));

    // What the app keeps with the Path Tracer engine (ADR 0020, 0051): grid, assets, mesh,
    // preview and path-tracer data; the quad grid's pools go (its layout stays).
    t.start();
    drop(quad_grid);
    t.row(&gpu, "Drop CPU quad grid (as the app)", None);
    t.row(&gpu, "Steady: Path Tracer engine", None);

    let pack_world = Arc::new(PackWorld {
        grid: Arc::clone(&grid),
        entities: Arc::new(entities),
        assets: Arc::new(assets),
        celestial,
        stack,
        render_distance: (radius as f32 + 0.5) * 16.0,
        far: None,
        mesh: Arc::new(mesh),
    });
    let mut sp = ShaderPackEngine::default();
    let mut sp_bytes = None;
    if let Some(pack) = &shaderpack {
        // Switching to the Shader Pack engine: the other engines' data goes first.
        t.start();
        pt.clear_world();
        preview.clear_world();
        t.row(
            &gpu,
            "Switch to Shader Pack: free preview and path tracer",
            None,
        );
        t.start();
        crate::shader_pack::build_now(
            &gpu,
            &mut sp,
            pack,
            &Default::default(),
            Arc::clone(&pack_world),
        )
        .unwrap();
        sp_bytes = sp.renderer().map(|r| r.world_gpu_bytes());
        t.row(
            &gpu,
            "Shader-pack build (geometry from the kept mesh)",
            sp_bytes,
        );
        t.row(&gpu, "Steady: Shader Pack engine", None);
    }

    // Freeing, to see what the process keeps.
    t.start();
    drop(sp);
    pt.clear_world();
    preview.clear_world();
    t.row(&gpu, "Free all engine data", None);
    t.start();
    drop(pack_world);
    drop(grid);
    t.row(&gpu, "Free assets and block grid", None);

    t.print();
    let per_chunk = |b: u64| b as f64 / chunks.max(1) as f64 / 1024.0;
    eprintln!("\n{chunks} chunks, {quads} quads; per loaded chunk:");
    eprintln!("| Structure | KiB per chunk | Bytes per quad |");
    eprintln!("|---|---|---|");
    let line = |name: &str, b: u64| {
        eprintln!(
            "| {name} | {:.0} | {:.1} |",
            per_chunk(b),
            b as f64 / quads.max(1) as f64
        );
    };
    line("Block grid + light", grid_bytes);
    line("Mesh (CPU)", mesh_bytes);
    line("Quad grid (CPU, freed after upload)", quad_grid_bytes);
    line("Preview (GPU)", preview_bytes);
    line("Path tracer (GPU)", pt_bytes);
    if let Some(b) = sp_bytes {
        line("Shader pack (GPU, vertices)", b);
    }
    assert!(chunks > 0, "no chunks loaded");
}
