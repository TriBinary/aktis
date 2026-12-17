//! Aktis desktop application entry point.

mod animate;
mod app;
mod autosave;
mod budget;
mod cli;
mod copy_settings;
mod denoising;
mod dumps;
mod ffmpeg;
mod fly;
mod focus;
mod framing;
mod gizmo;
#[cfg(test)]
mod gpu_turn;
mod headless;
mod history;
mod inspect;
mod iso;
mod job;
mod job_runner;
mod layout;
mod lens;
mod loader;
mod map_view;
mod menu_bar;
mod new_project;
mod open_documents;
mod orbit;
mod output;
mod pack_options;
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
mod skins;
mod sky_map;
mod strings;
mod template;
mod theme;
mod timeline_panel;
mod updates;
mod view_pictures;
mod viewport;
mod world_look;

use std::sync::Arc;

use eframe::egui_wgpu::{self, wgpu};

/// The window, taskbar and Dock icon. eframe shows its own default icon unless one is set,
/// and on macOS the runtime icon replaces the bundle's `.icns` in the Dock, so both use the
/// Aktis logo: Apple's icon grid on macOS, the cropped tile elsewhere (`scripts/make-icons.sh`).
fn app_icon() -> egui::IconData {
    #[cfg(target_os = "macos")]
    let png = include_bytes!("../assets/icon/aktis-256.png");
    #[cfg(not(target_os = "macos"))]
    let png = include_bytes!("../assets/icon/aktis-tile-256.png");
    eframe::icon_data::from_png_bytes(png).expect("embedded app icon is a valid PNG")
}

fn main() -> anyhow::Result<()> {
    env_logger::init();
    // The new version swapping itself in after an update (ADR 0057); never a window.
    if let Some(code) = aktis_update::finish_from_args(&std::env::args().collect::<Vec<_>>()) {
        std::process::exit(code);
    }
    let args = match cli::Command::parse(std::env::args().skip(1)) {
        Ok(cli::Command::Window(a)) if a.help => {
            print!("{}", cli::USAGE);
            return Ok(());
        }
        Ok(cli::Command::Window(a)) => a,
        Ok(cli::Command::Render(r)) if r.help => {
            print!("{}", cli::RENDER_USAGE);
            return Ok(());
        }
        Ok(cli::Command::Render(r)) => {
            // No window: render and exit (M15 task 11).
            if let Err(e) = headless::run(r) {
                eprintln!("error: {}", e.message());
                std::process::exit(e.code());
            }
            return Ok(());
        }
        Err(e) => {
            let render = std::env::args().nth(1).is_some_and(|a| a == "render");
            let usage = if render {
                cli::RENDER_USAGE
            } else {
                cli::USAGE
            };
            eprint!("error: {e:#}\n\n{usage}");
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

    // Finder's "open documents" events (M23 task 4): listened for before the event loop
    // starts, since a launch by double-click sends one while the app finishes launching.
    open_documents::install();

    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Aktis")
            .with_inner_size([1280.0, 800.0])
            .with_icon(app_icon()),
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
            // GPU timestamps time the path tracer's passes (M15 task 8); without them it
            // falls back to when the GPU reports work done.
            // The shader-pack engine's optional features (compute passes and images, M19
            // task 2) when the adapter has them.
            let features = adapter.features()
                & (wgpu::Features::TIMESTAMP_QUERY | aktis_sp::OPTIONAL_FEATURES);
            wgpu::DeviceDescriptor {
                label: Some("aktis device"),
                required_limits: limits,
                required_features: features,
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

#[cfg(test)]
mod tests {
    #[test]
    fn embedded_icons_decode() {
        for png in [
            &include_bytes!("../assets/icon/aktis-256.png")[..],
            &include_bytes!("../assets/icon/aktis-tile-256.png")[..],
        ] {
            let icon = eframe::icon_data::from_png_bytes(png).unwrap();
            assert_eq!((icon.width, icon.height), (256, 256));
        }
        // The runtime pick for this platform works too.
        assert_eq!(super::app_icon().width, 256);
    }
}
