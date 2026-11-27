//! Opt-in test: parse every blockstate in a real client jar. Set `AKTIS_TEST_CLIENT_JAR`.
//! Skips otherwise.

use aktis_assets::{AssetSource, AssetStack, BlockStateDef, ResourceLocation};

#[test]
fn parses_every_real_blockstate() {
    let Ok(jar) = std::env::var("AKTIS_TEST_CLIENT_JAR") else {
        eprintln!("AKTIS_TEST_CLIENT_JAR not set; skipping");
        return;
    };
    let mut stack = AssetStack::new();
    stack.push(AssetSource::ClientJar(jar.into())).unwrap();

    let (mut variants, mut multipart, mut weighted) = (0, 0, 0);
    let mut failures = Vec::new();
    for path in stack.list("assets/minecraft/blockstates").unwrap() {
        let name = path
            .strip_prefix("assets/minecraft/blockstates/")
            .and_then(|p| p.strip_suffix(".json"))
            .unwrap();
        let block = ResourceLocation::parse(name).unwrap();
        let def = match BlockStateDef::load(&stack, &block) {
            Ok(d) => d,
            Err(e) => {
                failures.push(format!("{block}: {e}"));
                continue;
            }
        };
        weighted += usize::from(def.is_position_dependent());
        match &def {
            BlockStateDef::Variants(vs) => {
                variants += 1;
                // Each variant's own key must select a model.
                for (props, _) in vs {
                    if def.models(props, [0, 0, 0]).is_empty() {
                        failures.push(format!("{block}: key {props:?} selects nothing"));
                    }
                }
            }
            BlockStateDef::Multipart(_) => multipart += 1,
        }
    }
    eprintln!("{variants} variants, {multipart} multipart, {weighted} weighted");
    assert!(failures.is_empty(), "{failures:#?}");
    assert!(variants + multipart > 500);
}
