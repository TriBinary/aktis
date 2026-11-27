# App (`aktis-app`)

## Purpose

The desktop application (binary `aktis`): opening worlds and packs, a viewport, a simple
settings panel, rendering and export.

## Status

**In progress.** Loads a world given on the command line and shows it in a fly-through
preview viewport. Project panel (pickers, selection, persisted choices) is Planned (M1 Task 10).

## Design

- **eframe 0.37 + wgpu.** Implement `eframe::App::ui`. Engines render into wgpu textures shown
  in the central panel.
- **Layout (planned):** left = project (world, selection, asset stack); centre = viewport;
  right = scene + engine settings; bottom = render progress / queue.
- **Simplicity rule:** each panel shows basic settings first; advanced ones go in collapsible
  "Advanced" sections.
- **Persistence:** window state through eframe `persistence`; projects as TOML files.

### Modules

| Module | Does |
|---|---|
| `main.rs` | Parses arguments, sets up eframe with the adapter's full wgpu limits, starts the app |
| `cli.rs` | Hand-parsed command line (no extra dependency) |
| `loader.rs` | `LoadTask`: opens the world, reads the selection, builds `MeshAssets` and meshes on a worker thread; progress over a channel |
| `app.rs` | `AktisApp`: settings panel (right) and viewport (centre); uploads the loaded world to the preview |
| `viewport.rs` | Renders the engine at the panel's pixel size and shows its output in egui |
| `fly.rs` | `FlyCamera`: movement, look and speed; edits `scene.camera` directly |

### Command line

```sh
aktis --jar <client.jar> --world <save folder> [--radius <chunks>] [--center <x>,<z>]
```

| Flag | Default | Meaning |
|---|---|---|
| `--jar` | — | Client jar with the vanilla assets (Prism: `libraries/com/mojang/minecraft/<v>/minecraft-<v>-client.jar`) |
| `--world` | — | Save folder (contains `level.dat`); must be given with `--jar` |
| `--radius` | 8 | Chunk radius around the centre; above 32 the app warns |
| `--center` | world spawn | Block `x,z` to centre the selection on |

With no arguments the app opens with an empty sky and a hint. The selection covers the full
build height (−64..319); Task 10 makes it configurable.

### GPU device

eframe creates the wgpu device. `main.rs` replaces `WgpuSetupCreateNew::device_descriptor` so
the device gets **`adapter.limits()`**: the block texture array can need more than wgpu's
default 256 layers (up to ~1 250 for every 26.3 texture; Metal and DX12 allow 2 048). The app
shares eframe's device and queue with the engines through `GpuContext`.

### Viewport

- Each frame, the viewport size in physical pixels (`rect × pixels_per_point`, clamped to
  `max_texture_dimension_2d`) is the render resolution. The engine re-renders only when the
  scene, size or world changed; otherwise the last image is reused.
- The engine's `EngineOutput` view is registered once with egui-wgpu
  (`register_native_texture`, nearest filtering, 1:1 pixels) and re-pointed with
  `update_egui_texture_from_wgpu_texture` when its `generation` changes (resize).
- The preview submits its command buffer on the shared queue before egui's, so egui samples
  the finished frame.
- Overlays: frame rate and speed (top left); loading progress, errors or the no-world hint
  (centre).
- Engine selector: Preview is active; Path Tracer and Shader Pack are shown greyed out.
- When a world finishes loading, the camera is put 40 blocks south-east of the centre and 30
  up, looking at it.

### Fly camera

| Input | Action |
|---|---|
| W / S | Forward / back along the view direction |
| A / D | Left / right, parallel to the ground |
| Space / Shift | Straight up / down |
| Ctrl (held) | ×4 speed |
| Right-drag | Look (0.2° per point; pitch limited to ±89.5°) |
| Scroll (over viewport) | Speed ×1.2 per wheel notch, 0.5–500 blocks/s (default 10) |

Keys are ignored while a text field has keyboard focus. The app redraws continuously only
while the camera moves or turns; the frame rate readout shows "idle" otherwise.

## Open questions

- Mouse look uses right-drag with the cursor hidden but not captured, so a long drag stops at
  the screen edge. (Default: fine for M1; add pointer capture if it bothers in practice.)
- Translations (English + Chinese)? (Default: English first, keep strings in one module so
  i18n can be added later.)
