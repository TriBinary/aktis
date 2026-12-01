//! Opt-in test: load every item definition in a real client jar, select its models for an
//! item frame and bake them. Set `AKTIS_TEST_CLIENT_JAR` (optionally `AKTIS_TEST_PACKS`, like
//! `model_real.rs`); skips otherwise.

use std::collections::BTreeMap;
use std::time::Instant;

use aktis_assets::{AssetStack, DisplayContext, ItemDefinition, ModelBaker, ResourceLocation};

#[test]
fn bakes_every_real_item_model() {
    let Ok(jar) = std::env::var("AKTIS_TEST_CLIENT_JAR") else {
        eprintln!("AKTIS_TEST_CLIENT_JAR not set; skipping");
        return;
    };
    let packs: Vec<std::path::PathBuf> = std::env::var_os("AKTIS_TEST_PACKS")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    let (stack, _) = AssetStack::open(jar.as_ref(), &packs).unwrap();
    let mut baker = ModelBaker::new(&stack);

    let start = Instant::now();
    let (mut items, mut empty, mut models, mut quads, mut generated) = (0, 0, 0, 0, 0);
    let mut unsupported: BTreeMap<String, usize> = BTreeMap::new();
    let mut most = (0, String::new());
    for path in stack.list("assets/minecraft/items").unwrap() {
        let name = &path["assets/minecraft/items/".len()..path.len() - ".json".len()];
        let def = ItemDefinition::load(&stack, &ResourceLocation::parse(name).unwrap())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        items += 1;
        let sel = def.select(DisplayContext::Fixed);
        for u in &sel.unsupported {
            *unsupported.entry(u.clone()).or_default() += 1;
        }
        if sel.models.is_empty() {
            empty += 1;
        }
        let mut item_quads = 0;
        for m in &sel.models {
            let baked = baker
                .bake_item(&m.model)
                .unwrap_or_else(|e| panic!("{name}: {}: {e}", m.model));
            models += 1;
            if baker.resolve(&m.model).unwrap().generated {
                generated += 1;
            }
            item_quads += baked.model.quads.len();
            assert!(
                baked
                    .model
                    .quads
                    .iter()
                    .all(|q| q.positions.iter().all(|p| p.is_finite())),
                "{name}"
            );
        }
        quads += item_quads;
        if item_quads > most.0 {
            most = (item_quads, name.to_owned());
        }
    }
    eprintln!(
        "{items} items in {:.0} ms: {models} models ({generated} generated), {quads} quads \
         (most: {} with {}), {empty} draw nothing",
        start.elapsed().as_secs_f64() * 1000.0,
        most.1,
        most.0
    );
    eprintln!("unsupported: {unsupported:?}");
    assert!(items > 0);
}
