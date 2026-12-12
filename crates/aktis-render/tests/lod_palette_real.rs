//! Opt-in test (M8 task 5): far-terrain colours for a real save with a real client jar.
//! Needs `AKTIS_TEST_CLIENT_JAR` and `AKTIS_TEST_WORLD`; skips otherwise. Reads the far
//! terrain within `AKTIS_TEST_FAR` chunks (default 32) of spawn, builds the palette of
//! every state its columns use and prints the most common ones with their colours (sRGB
//! hex). Checks that grass is green, water blue, sand yellowish and stone grey, and that
//! no common state falls back to grey. Prints the far mesh's quads with and without the
//! columns' gaps (M22 task 4).

use std::collections::HashMap;
use std::time::Instant;

use aktis_assets::{AssetSource, AssetStack};
use aktis_render::lod::{LinearRgb, LodPalette};
use aktis_render::mesh::MeshAssets;
use aktis_world::lod::FarArea;
use aktis_world::{AIR, BlockStates, Dimension, World};

fn hex(c: LinearRgb) -> String {
    let s = |v: f32| {
        let v = v.clamp(0.0, 1.0);
        let e = if v <= 0.003_130_8 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        };
        (e * 255.0).round() as u8
    };
    format!("#{:02X}{:02X}{:02X}", s(c[0]), s(c[1]), s(c[2]))
}

#[test]
fn far_colours_for_a_real_save() {
    let (Ok(jar), Ok(save)) = (
        std::env::var("AKTIS_TEST_CLIENT_JAR"),
        std::env::var("AKTIS_TEST_WORLD"),
    ) else {
        eprintln!("AKTIS_TEST_CLIENT_JAR / AKTIS_TEST_WORLD not set; skipping");
        return;
    };
    let far: i32 = std::env::var("AKTIS_TEST_FAR")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(32);
    let world = World::open(&save).unwrap();
    let spawn = world.info().spawn.unwrap_or_default();
    let area = FarArea {
        center: (spawn.x.div_euclid(16), spawn.z.div_euclid(16)),
        detail_radius: -1,
        far_radius: far,
    };
    let mut states = BlockStates::default();
    let (terrain, _) = world
        .load_far(
            Dimension::Overworld,
            &area,
            &mut states,
            &mut aktis_world::Biomes::default(),
            |_, _| {},
        )
        .unwrap();
    let mut stack = AssetStack::new();
    stack.push(AssetSource::ClientJar(jar.into())).unwrap();
    let assets = MeshAssets::build(&stack, &states);
    let t = Instant::now();
    let palette = LodPalette::build_for(&assets, &states);
    eprintln!(
        "{} states, palette in {:.1} ms ({} texture layers)",
        palette.len(),
        t.elapsed().as_secs_f64() * 1e3,
        assets.textures().layer_count()
    );

    // The preview's far mesh: quads and bytes per column (the memory estimate's input).
    let t = Instant::now();
    let far_mesh = aktis_render::lod::mesh_far(&terrain, &palette);
    let columns = terrain.column_count().max(1) as f64;
    eprintln!(
        "far mesh: {} quads ({:.2} per column), {:.1} MiB ({:.0} B per column), {} tiles, {:.0} ms",
        far_mesh.quad_count(),
        far_mesh.quad_count() as f64 / columns,
        far_mesh.heap_bytes() as f64 / 1048576.0,
        far_mesh.heap_bytes() as f64 / columns,
        far_mesh.tiles.len(),
        t.elapsed().as_secs_f64() * 1e3
    );
    // The same columns without their gaps (M22 task 4): the heightfield's mesh.
    let flat = aktis_world::lod::FarTerrain::from_chunks(
        *terrain.area(),
        terrain
            .chunks()
            .iter()
            .map(|c| (c.cx, c.cz, c.level, terrain.columns(c).to_vec())),
    );
    let t = Instant::now();
    let flat_mesh = aktis_render::lod::mesh_far(&flat, &palette);
    eprintln!(
        "without gaps ({} gaps): {} quads ({:.2} per column), {:.0} ms",
        terrain.gap_count(),
        flat_mesh.quad_count(),
        flat_mesh.quad_count() as f64 / columns,
        t.elapsed().as_secs_f64() * 1e3
    );

    let mut counts: HashMap<u16, usize> = HashMap::new();
    for chunk in terrain.chunks() {
        for c in terrain.columns(chunk) {
            if !c.is_empty() {
                *counts.entry(c.state).or_default() += 1;
                if c.is_wet() {
                    *counts.entry(c.floor_state).or_default() += 1;
                }
            }
        }
    }
    let total: usize = counts.values().sum();
    let mut by_count: Vec<_> = counts.into_iter().collect();
    by_count.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut greys = Vec::new();
    for (id, n) in &by_count {
        let c = palette.color(*id);
        let share = *n as f64 / total as f64;
        if share >= 0.002 {
            eprintln!("{:>6.2} %  {}  {}", share * 100.0, hex(c), states.get(*id));
        }
        if c == LodPalette::GREY && *id != AIR {
            greys.push((states.get(*id).to_string(), share));
        }
    }
    eprintln!("states left grey: {greys:?}");

    // The most common state of `name` that isn't snowy.
    let color_of = |name: &str| {
        by_count
            .iter()
            .find(|(id, _)| {
                let s = states.get(*id);
                s.name == name && s.properties.get("snowy").is_none_or(|v| v != "true")
            })
            .map(|(id, _)| palette.color(*id))
    };
    if let Some((id, _)) = by_count
        .iter()
        .find(|(id, _)| states.get(*id).properties.get("snowy").map(String::as_str) == Some("true"))
    {
        let c = palette.color(*id);
        assert!(
            c.iter().all(|&v| v > 0.8),
            "snowy {} {}",
            states.get(*id),
            hex(c)
        );
    }
    if let Some(c) = color_of("minecraft:grass_block") {
        assert!(c[1] > c[0] && c[1] > c[2], "grass {}", hex(c));
    }
    if let Some(c) = color_of("minecraft:water") {
        assert!(c[2] > c[0] && c[2] > c[1], "water {}", hex(c));
    }
    if let Some(c) = color_of("minecraft:sand") {
        assert!(c[0] > c[2] && c[1] > c[2], "sand {}", hex(c));
    }
    if let Some(c) = color_of("minecraft:stone") {
        let (lo, hi) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
        assert!(hi - lo < 0.03, "stone {}", hex(c));
    }
    let grey_share: f64 = greys.iter().map(|(_, s)| s).sum();
    assert!(
        grey_share < 0.001,
        "{grey_share:.4} of columns are grey: {greys:?}"
    );
}
