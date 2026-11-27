//! Opt-in test: bake every model referenced by every blockstate in a real client jar.
//! Set `AKTIS_TEST_CLIENT_JAR`. Skips otherwise.

use aktis_assets::{
    AssetSource, AssetStack, BlockStateDef, MISSING_LAYER, ModelBaker, ModelRef, ResourceLocation,
    TextureArray, referenced_textures,
};

#[test]
fn bakes_every_real_block_model() {
    let Ok(jar) = std::env::var("AKTIS_TEST_CLIENT_JAR") else {
        eprintln!("AKTIS_TEST_CLIENT_JAR not set; skipping");
        return;
    };
    let mut stack = AssetStack::new();
    stack.push(AssetSource::ClientJar(jar.into())).unwrap();
    let mut baker = ModelBaker::new(&stack);

    let mut refs: Vec<ModelRef> = Vec::new();
    for path in stack.list("assets/minecraft/blockstates").unwrap() {
        let name = &path["assets/minecraft/blockstates/".len()..path.len() - ".json".len()];
        let def = BlockStateDef::load(&stack, &ResourceLocation::parse(name).unwrap()).unwrap();
        match def {
            BlockStateDef::Variants(vs) => {
                refs.extend(vs.into_iter().flat_map(|(_, m)| m.choices().to_vec()))
            }
            BlockStateDef::Multipart(cs) => {
                refs.extend(cs.into_iter().flat_map(|c| c.apply.choices().to_vec()))
            }
        }
    }

    let (mut baked, mut quads, mut empty) = (0, 0, 0);
    let mut models = Vec::new();
    let mut failures = Vec::new();
    for r in &refs {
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
    eprintln!(
        "{} model refs, {baked} baked, {quads} quads, {empty} without elements",
        refs.len()
    );

    let textures = referenced_textures(models.iter().map(|m| m.as_ref()));
    let start = std::time::Instant::now();
    let array = TextureArray::build(&stack, textures.iter().cloned());
    let bytes: usize = (0..array.mip_level_count())
        .map(|l| array.mip_data(l).len())
        .sum();
    eprintln!(
        "{} textures -> {} layers of {}px, {} mips, {:.1} MiB, built in {:?}",
        textures.len(),
        array.layer_count(),
        array.size(),
        array.mip_level_count(),
        bytes as f64 / (1024.0 * 1024.0),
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
