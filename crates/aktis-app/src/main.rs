//! Aktis desktop application entry point.

mod animate;
mod app;
mod autosave;
mod budget;
mod cli;
mod denoising;
mod ffmpeg;
mod fly;
mod history;
mod job;
mod job_runner;
mod loader;
mod new_project;
mod orbit;
mod output;
mod packs;
mod playback;
mod project;
mod project_dir;
mod project_file;
mod pt_panel;
mod queue;
mod recent;
mod render_history;
mod shader_pack;
mod timeline_panel;
mod viewport;

use std::sync::Arc;

use eframe::egui_wgpu::{self, wgpu};

fn main() -> anyhow::Result<()> {
    env_logger::init();
    let args = match cli::Args::parse(std::env::args().skip(1)) {
        Ok(a) if a.help => {
            print!("{}", cli::USAGE);
            return Ok(());
        }
        Ok(a) => a,
        Err(e) => {
            eprint!("error: {e:#}\n\n{}", cli::USAGE);
            std::process::exit(2);
        }
    };
    log::info!("starting Aktis {}", env!("CARGO_PKG_VERSION"));
    if aktis_pt::denoise::AVAILABLE {
        // Loading OIDN's libraries and weights takes a moment: check it off the UI thread.
        std::thread::spawn(|| match aktis_pt::denoise::probe() {
            Ok(info) => log::info!(
                "denoiser: Open Image Denoise {} ({})",
                aktis_pt::denoise::OIDN_VERSION,
                info.device
            ),
            Err(e) => log::warn!("denoiser unavailable: {e}"),
        });
    }

    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Aktis")
            .with_inner_size([1280.0, 800.0]),
        ..Default::default()
    };
    // Ask for everything the adapter supports: the block texture array needs ~1 250 layers,
    // far above wgpu's default limit of 256.
    if let egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        setup.device_descriptor = Arc::new(|adapter| {
            let info = adapter.get_info();
            let limits = adapter.limits();
            log::info!(
                "GPU: {} ({:?}); max texture array layers {}",
                info.name,
                info.backend,
                limits.max_texture_array_layers
            );
            wgpu::DeviceDescriptor {
                label: Some("aktis device"),
                required_limits: limits,
                ..Default::default()
            }
        });
    }
    eframe::run_native(
        "Aktis",
        options,
        Box::new(move |cc| Ok(Box::new(app::AktisApp::new(cc, args)?))),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}
