//! Opt-in test of biome colours against a real client jar (M10 task 2). Set
//! `AKTIS_TEST_CLIENT_JAR` to the jar path. Skips otherwise.

use aktis_assets::{AssetSource, AssetStack, BiomeColors};

fn hex(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

#[test]
fn real_jar_biome_colours() {
    let Ok(jar) = std::env::var("AKTIS_TEST_CLIENT_JAR") else {
        eprintln!("AKTIS_TEST_CLIENT_JAR not set; skipping");
        return;
    };
    let mut stack = AssetStack::new();
    stack
        .push(AssetSource::ClientJar(jar.into()))
        .expect("open jar");
    let colors = BiomeColors::load(&stack, &[]);
    eprintln!("{} biomes", colors.len());
    assert!(colors.len() >= 60, "vanilla has over 60 biomes");
    for b in [
        "plains",
        "forest",
        "dark_forest",
        "swamp",
        "badlands",
        "snowy_plains",
    ] {
        let t = colors.tints(&format!("minecraft:{b}"));
        eprintln!(
            "{b}: grass {} foliage {} dry {} water {}",
            hex(t.grass_at(0, 0)),
            hex(t.foliage),
            hex(t.dry_foliage),
            hex(t.water)
        );
    }
    // The commonly documented plains colours come out of the colormaps.
    let plains = colors.tints("minecraft:plains");
    assert_eq!(hex(plains.grass), "#91BD59");
    assert_eq!(hex(plains.foliage), "#77AB2F");
    assert_eq!(hex(plains.water), "#3F76E4");
    // Fixed colours from the biome files.
    assert_eq!(hex(colors.tints("minecraft:badlands").grass), "#90814D");
    assert_eq!(hex(colors.tints("minecraft:swamp").water), "#617B64");
}
