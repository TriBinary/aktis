//! Opt-in test: bake every model referenced by every blockstate in a real client jar.
//! Set `AKTIS_TEST_CLIENT_JAR` (and optionally `AKTIS_TEST_PACKS`, resource packs separated
//! like `PATH`, lowest priority first; `AKTIS_TEST_TEXTURE_SIZE` for the layer cap). Skips
//! otherwise. Blockstates that only a pack has (no such block in the game) are reported but
//! don't fail the test: packs ship stray files, and no world can contain those blocks.

use aktis_assets::{
    AssetStack, BlockStateDef, DEFAULT_MAX_TEXTURE_SIZE, MISSING_LAYER, ModelBaker, ModelRef,
    ResourceLocation, TextureArray, referenced_textures,
};

#[test]
fn bakes_every_real_block_model() {
    let Ok(jar) = std::env::var("AKTIS_TEST_CLIENT_JAR") else {
        eprintln!("AKTIS_TEST_CLIENT_JAR not set; skipping");
        return;
    };
    let packs: Vec<std::path::PathBuf> = std::env::var_os("AKTIS_TEST_PACKS")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    let (stack, warnings) = AssetStack::open(jar.as_ref(), &packs).unwrap();
    for w in &warnings {
        eprintln!("pack warning: {w}");
    }
    let mut baker = ModelBaker::new(&stack);
    let game_blocks: std::collections::HashSet<String> = AssetStack::open(jar.as_ref(), &[])
        .unwrap()
        .0
        .list("assets/minecraft/blockstates")
        .unwrap()
        .into_iter()
        .collect();

    // (model, from a blockstate only a pack has)
    let mut refs: Vec<(ModelRef, bool)> = Vec::new();
    for path in stack.list("assets/minecraft/blockstates").unwrap() {
        let pack_only = !game_blocks.contains(&path);
        let name = &path["assets/minecraft/blockstates/".len()..path.len() - ".json".len()];
        let def = BlockStateDef::load(&stack, &ResourceLocation::parse(name).unwrap()).unwrap();
        let models: Vec<ModelRef> = match def {
            BlockStateDef::Variants(vs) => vs
                .into_iter()
                .flat_map(|(_, m)| m.choices().to_vec())
                .collect(),
            BlockStateDef::Multipart(cs) => cs
                .into_iter()
                .flat_map(|c| c.apply.choices().to_vec())
                .collect(),
        };
        refs.extend(models.into_iter().map(|m| (m, pack_only)));
    }

    let (mut baked, mut quads, mut empty) = (0, 0, 0);
    let mut models = Vec::new();
    let mut failures = Vec::new();
    let mut pack_only_failures = Vec::new();
    for (r, pack_only) in &refs {
        let failures = if *pack_only {
            &mut pack_only_failures
        } else {
            &mut failures
        };
        match baker.bake(r) {
            Ok(m) => {
                baked += 1;
                models.push(m.clone());
                quads += m.quads.len();
                empty += usize::from(m.quads.is_empty());
                for q in &m.quads {
                    if q.texture.is_none() {
                        failures.push(format!("{}: unresolved texture", r.model));
                    }
                    let bad_pos = q
                        .positions
                        .iter()
                        .any(|p| !p.is_finite() || p.min_element() < -1.0 || p.max_element() > 2.0);
                    let bad_uv = q.uvs.iter().any(|uv| !uv.is_finite());
                    if bad_pos || bad_uv || !q.normal.is_normalized() {
                        failures.push(format!("{}: bad geometry {q:?}", r.model));
                    }
                }
            }
            Err(e) => failures.push(format!("{}: {e}", r.model)),
        }
    }
    failures.sort();
    failures.dedup();
    pack_only_failures.sort();
    pack_only_failures.dedup();
    for f in &pack_only_failures {
        eprintln!("ignored (blockstate only in a pack, not a game block): {f}");
    }
    eprintln!(
        "{} model refs, {baked} baked, {quads} quads, {empty} without elements",
        refs.len()
    );

    let textures = referenced_textures(models.iter().map(|m| m.as_ref()));
    let start = std::time::Instant::now();
    let cap = std::env::var("AKTIS_TEST_TEXTURE_SIZE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_MAX_TEXTURE_SIZE);
    let array = TextureArray::build_capped(&stack, textures.iter().cloned(), cap);
    eprintln!(
        "{} textures with {} packs -> {} layers of {}px (needs {}px, {} scaled down), {} mips, \
         {:.1} MiB incl. PBR, LabPBR maps (normal, specular): {:?}, built in {:?}",
        textures.len(),
        packs.len(),
        array.layer_count(),
        array.size(),
        array.natural_size(),
        array.downscaled(),
        array.mip_level_count(),
        array.bytes() as f64 / (1024.0 * 1024.0),
        array.pbr_layer_counts(),
        start.elapsed()
    );
    for t in &textures {
        if array.layer(t) == MISSING_LAYER {
            failures.push(format!("texture {t} failed to load"));
        }
    }

    assert!(
        failures.is_empty(),
        "{} failures: {:#?}",
        failures.len(),
        &failures[..failures.len().min(30)]
    );
}
