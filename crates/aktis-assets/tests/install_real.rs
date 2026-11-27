//! Opt-in test against a real launcher folder. Set `AKTIS_TEST_LAUNCHER_DIR` to a vanilla
//! `.minecraft` folder, a Prism Launcher data folder or a Prism instance folder. Skips otherwise.

#[test]
fn scans_real_launcher_dir() {
    let Ok(dir) = std::env::var("AKTIS_TEST_LAUNCHER_DIR") else {
        eprintln!("AKTIS_TEST_LAUNCHER_DIR not set; skipping");
        return;
    };
    let instances = aktis_assets::install::scan_dir(dir.as_ref()).expect("scan failed");
    assert!(!instances.is_empty(), "no instances found in {dir}");
    for i in &instances {
        let saves = i.saves().expect("listing saves failed");
        let packs = i.resource_packs().expect("listing packs failed");
        eprintln!(
            "{} ({:?}, {}): jar={} saves={:?} packs={}",
            i.name,
            i.launcher,
            i.version,
            i.has_client_jar(),
            saves.iter().map(|s| &s.name).collect::<Vec<_>>(),
            packs.len()
        );
    }
    assert!(
        instances.iter().any(|i| i.has_client_jar()),
        "no instance has a client jar"
    );
}
