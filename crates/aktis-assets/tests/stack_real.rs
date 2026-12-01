//! Opt-in test against a real client jar. Set `AKTIS_TEST_CLIENT_JAR` to the jar path.
//! Skips otherwise.

use aktis_assets::{AssetSource, AssetStack, ResourceLocation};

#[test]
fn reads_real_client_jar() {
    let Ok(jar) = std::env::var("AKTIS_TEST_CLIENT_JAR") else {
        eprintln!("AKTIS_TEST_CLIENT_JAR not set; skipping");
        return;
    };
    let mut stack = AssetStack::new();
    stack
        .push(AssetSource::ClientJar(jar.into()))
        .expect("open jar");

    let stone = ResourceLocation::parse("minecraft:stone").unwrap();
    let json = stack.read_asset(&stone, "blockstates", "json").unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&json).expect("stone blockstate JSON");
    assert!(parsed.get("variants").is_some() || parsed.get("multipart").is_some());

    let tex = ResourceLocation::parse("block/stone").unwrap();
    let png = stack.read_asset(&tex, "textures", "png").unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");

    let blockstates = stack.list("assets/minecraft/blockstates").unwrap();
    let models = stack.list("assets/minecraft/models/block").unwrap();
    eprintln!(
        "{} blockstates, {} block models, namespaces {:?}",
        blockstates.len(),
        models.len(),
        stack.namespaces().unwrap()
    );
    assert!(blockstates.len() > 500, "suspiciously few blockstates");
    assert!(stack.namespaces().unwrap().contains("minecraft"));

    let format = stack.game_pack_format();
    eprintln!("resource-pack format: {format:?}");
    assert!(format.is_some(), "version.json has no pack_version");
}
