//! Player-head skins (M16 task 4): finds the skins a world's player heads need, reads them
//! from the cache folder and, only when the user turned Home › Minecraft › Skins › Download
//! on, fetches the missing ones from Mojang. See `docs/subsystems/app.md` → "Player-head
//! skins".
//!
//! - A head whose profile carries a `textures` property (player heads and custom heads)
//!   names its skin's URL on `textures.minecraft.net`; only that host is fetched from.
//! - A profile with only a UUID, or only a name, is looked up on Mojang's session server
//!   (by name: the profile API first), only with downloads on.
//! - Skins are cached as `<cache>/Aktis/skins/<texture hash>.png` and kept: a texture's URL
//!   changes whenever its picture does. Cached skins are used with downloads off too.
//! - Players drawn from the save (M17) are looked up by UUID the same way, only with
//!   downloads on; without them they wear the default skin.
//! - Failures are logged and leave the head on its default skin; nothing is retried within a
//!   load.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use aktis_assets::{SkinOwner, SkinTexture, Skins, decode_skin, decode_textures};
use aktis_world::{BlockEntityKind, BlockGrid, Entity, EntityKind, Profile};

/// Downloads at once.
const WORKERS: usize = 8;
/// Time allowed for each request.
const TIMEOUT: Duration = Duration::from_secs(5);
/// The largest response read (skins are a few KiB).
const MAX_BYTES: u64 = 1 << 20;

/// Whether skins may be downloaded: the app sets it from the saved library; the command line
/// never does.
static DOWNLOADS: AtomicBool = AtomicBool::new(false);

/// Turns downloading on or off for later loads.
pub fn set_downloads(on: bool) {
    DOWNLOADS.store(on, Ordering::Relaxed);
}

/// Whether downloading is on.
pub fn downloads() -> bool {
    DOWNLOADS.load(Ordering::Relaxed)
}

/// The skin cache: `Aktis/skins` in the OS cache folder (macOS `~/Library/Caches`,
/// Windows `%LOCALAPPDATA%`).
pub fn cache_dir() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|d| d.cache_dir().join("Aktis").join("skins"))
}

/// Fetching a URL's bytes (the network, or a stand-in in tests).
pub trait Fetch: Sync {
    /// The body of a successful `GET url`.
    fn get(&self, url: &str) -> Result<Vec<u8>, String>;
}

/// Fetching over HTTPS with `ureq` (rustls).
pub struct Http(ureq::Agent);

impl Http {
    /// An agent with [`TIMEOUT`] per request.
    pub fn new() -> Self {
        Self(
            ureq::Agent::config_builder()
                .timeout_global(Some(TIMEOUT))
                .build()
                .into(),
        )
    }
}

impl Fetch for Http {
    fn get(&self, url: &str) -> Result<Vec<u8>, String> {
        let mut response = self.0.get(url).call().map_err(|e| e.to_string())?;
        response
            .body_mut()
            .with_config()
            .limit(MAX_BYTES)
            .read_to_vec()
            .map_err(|e| e.to_string())
    }
}

/// The skins `grid`'s player heads and the players among `entities` need: from `cache`, and
/// with `download` from `fetch` (new skins are written to `cache`).
pub fn gather(
    grid: &BlockGrid,
    entities: &[Entity],
    download: bool,
    cache: Option<&Path>,
    fetch: &dyn Fetch,
) -> Skins {
    let mut skins = Skins::new();
    let profiles: Vec<&Profile> = grid
        .block_entities()
        .filter_map(|e| match &e.kind {
            BlockEntityKind::Skull(s) if is_player_head(&grid.state(e.pos).name) => {
                s.profile.as_ref()
            }
            _ => None,
        })
        .filter(|p| p.texture.is_none())
        .collect();
    let players: BTreeSet<u128> = entities
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Player(p) => p.id,
            _ => None,
        })
        .collect();
    if profiles.is_empty() && players.is_empty() {
        return skins;
    }
    let mut wanted: BTreeMap<String, String> = BTreeMap::new();
    let mut owners: BTreeSet<OwnerQuery> = players.iter().map(|&id| OwnerQuery::Id(id)).collect();
    for p in &profiles {
        if let Some(t) = p.textures.as_deref().and_then(decode_textures) {
            wanted.insert(t.hash, t.url);
        } else if let Some(id) = p.id {
            owners.insert(OwnerQuery::Id(id));
        } else if let Some(name) = p.name.as_deref().filter(|n| valid_name(n)) {
            owners.insert(OwnerQuery::Name(name.to_lowercase()));
        }
    }
    if download && !owners.is_empty() {
        let owners: Vec<OwnerQuery> = owners.into_iter().collect();
        for (owner, texture) in parallel(&owners, |o| look_up(o, fetch)) {
            if let Some(t) = texture {
                wanted.insert(t.hash.clone(), t.url.clone());
                skins.insert_owner(owner.key(), t);
            }
        }
    }
    let wanted: Vec<(String, String)> = wanted.into_iter().collect();
    let (mut cached, mut fetched, mut failed) = (0, 0, 0);
    for ((hash, _), result) in parallel(&wanted, |(hash, url)| {
        load_skin(hash, url, download, cache, fetch)
    }) {
        match result {
            Some((image, from_cache)) => {
                if from_cache {
                    cached += 1;
                } else {
                    fetched += 1;
                }
                skins.insert_image(&hash, image);
            }
            None => failed += 1,
        }
    }
    log::info!(
        "skins: {} heads, {} players, {cached} cached, {fetched} downloaded, {failed} missing{}",
        profiles.len(),
        players.len(),
        if download { "" } else { " (downloads off)" }
    );
    skins
}

fn is_player_head(name: &str) -> bool {
    matches!(
        name.split(':').next_back(),
        Some("player_head" | "player_wall_head")
    )
}

/// A player name the game allows (so it is safe in a URL).
fn valid_name(name: &str) -> bool {
    (1..=16).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum OwnerQuery {
    Id(u128),
    Name(String),
}

impl OwnerQuery {
    fn key(&self) -> SkinOwner {
        match self {
            Self::Id(id) => SkinOwner::Id(*id),
            Self::Name(n) => SkinOwner::name(n),
        }
    }
}

/// The skin of a profile known only by UUID or name, from Mojang's APIs.
fn look_up(owner: &OwnerQuery, fetch: &dyn Fetch) -> Option<SkinTexture> {
    let json = |url: &str| -> Option<serde_json::Value> {
        let body = fetch
            .get(url)
            .map_err(|e| log::warn!("skin lookup {url}: {e}"))
            .ok()?;
        serde_json::from_slice(&body)
            .map_err(|e| log::warn!("skin lookup {url}: {e}"))
            .ok()
    };
    let id = match owner {
        OwnerQuery::Id(id) => format!("{id:032x}"),
        OwnerQuery::Name(name) => {
            let v = json(&format!(
                "https://api.mojang.com/users/profiles/minecraft/{name}"
            ))?;
            let id = v.get("id")?.as_str()?.to_owned();
            if id.len() != 32 || !id.chars().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            id
        }
    };
    let v = json(&format!(
        "https://sessionserver.mojang.com/session/minecraft/profile/{id}"
    ))?;
    v.get("properties")?
        .as_array()?
        .iter()
        .find(|p| p.get("name").and_then(|n| n.as_str()) == Some("textures"))
        .and_then(|p| p.get("value")?.as_str())
        .and_then(decode_textures)
}

/// A skin from the cache, else (with `download`) from its URL, written to the cache. The
/// flag says whether it came from the cache.
fn load_skin(
    hash: &str,
    url: &str,
    download: bool,
    cache: Option<&Path>,
    fetch: &dyn Fetch,
) -> Option<(aktis_assets::RgbaImage, bool)> {
    let file = cache.map(|c| c.join(format!("{hash}.png")));
    if let Some(f) = &file
        && let Ok(bytes) = std::fs::read(f)
    {
        match decode_skin(&bytes) {
            Ok(image) => return Some((image, true)),
            Err(e) => log::warn!("cached skin {}: {e}", f.display()),
        }
    }
    if !download {
        return None;
    }
    let bytes = fetch
        .get(url)
        .map_err(|e| log::warn!("skin {url}: {e}"))
        .ok()?;
    let image = decode_skin(&bytes)
        .map_err(|e| log::warn!("skin {url}: {e}"))
        .ok()?;
    if let Some(f) = &file
        && let Err(e) = write_atomically(f, &bytes)
    {
        log::warn!("caching skin {}: {e}", f.display());
    }
    Some((image, false))
}

/// Writes `bytes` to a temporary file next to `path`, then renames it into place.
fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

/// Runs `f` on every item with up to [`WORKERS`] threads; results in item order.
fn parallel<T: Sync + Clone + Send, R: Send>(
    items: &[T],
    f: impl Fn(&T) -> R + Sync,
) -> Vec<(T, R)> {
    let next = AtomicUsize::new(0);
    let mut results: Vec<(usize, R)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..WORKERS.min(items.len()))
            .map(|_| {
                scope.spawn(|| {
                    let mut out = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(i) else { break };
                        out.push((i, f(item)));
                    }
                    out
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().expect("skin worker"))
            .collect()
    });
    results.sort_by_key(|(i, _)| *i);
    results
        .into_iter()
        .map(|(i, r)| (items[i].clone(), r))
        .collect()
}

/// Project subfolder that holds prop skins (M17 task 4).
pub const PROP_SKIN_FOLDER: &str = "skins";

/// Copies a skin PNG (`bytes`, named after `stem`) into `root/skins/` and returns the path
/// to store in the prop (`skins/<stem>.png`) and whether its arms are slim (guessed from
/// the arm pixels). A different file there under that name gets a number (`stem-2.png`…);
/// the same bytes reuse it.
pub fn import_prop_skin(root: &Path, stem: &str, bytes: &[u8]) -> Result<(String, bool), String> {
    let image = decode_skin(bytes).map_err(|e| e.to_string())?;
    let slim = aktis_assets::skin_is_slim(&image);
    let dir = root.join(PROP_SKIN_FOLDER);
    std::fs::create_dir_all(&dir).map_err(|e| format!("can't create {}: {e}", dir.display()))?;
    let stem: String = stem
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .collect();
    let stem = if stem.is_empty() {
        "skin".to_owned()
    } else {
        stem
    };
    for n in 1.. {
        let name = if n == 1 {
            format!("{stem}.png")
        } else {
            format!("{stem}-{n}.png")
        };
        let target = dir.join(&name);
        match std::fs::read(&target) {
            Ok(existing) if existing == bytes => {
                return Ok((format!("{PROP_SKIN_FOLDER}/{name}"), slim));
            }
            Ok(_) => continue,
            Err(_) => {
                std::fs::write(&target, bytes)
                    .map_err(|e| format!("can't write {}: {e}", target.display()))?;
                return Ok((format!("{PROP_SKIN_FOLDER}/{name}"), slim));
            }
        }
    }
    unreachable!("the loop returns")
}

/// The skin PNG of the player called `name` from Mojang's APIs, and whether its model is
/// slim (as the profile says).
pub fn download_by_name(name: &str, fetch: &dyn Fetch) -> Result<(Vec<u8>, bool), String> {
    if !valid_name(name) {
        return Err(format!("\"{name}\" isn't a player name"));
    }
    let texture = look_up(&OwnerQuery::Name(name.to_owned()), fetch)
        .ok_or_else(|| format!("no skin found for {name}"))?;
    let bytes = fetch.get(&texture.url)?;
    decode_skin(&bytes).map_err(|e| e.to_string())?;
    Ok((bytes, texture.slim))
}

/// A skin download by player name running on its own thread (the Props tab's Download).
pub struct SkinDownload {
    /// The player name asked for.
    pub name: String,
    rx: std::sync::mpsc::Receiver<Result<(Vec<u8>, bool), String>>,
}

impl SkinDownload {
    /// Starts downloading `name`'s skin; `wake` is called when it is done.
    pub fn spawn(name: &str, wake: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let owned = name.to_owned();
        std::thread::spawn(move || {
            let _ = tx.send(download_by_name(&owned, &Http::new()));
            wake();
        });
        Self {
            name: name.to_owned(),
            rx,
        }
    }

    /// The result once the download is done.
    pub fn poll(&self) -> Option<Result<(Vec<u8>, bool), String>> {
        match self.rx.try_recv() {
            Ok(r) => Some(r),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Some(Err("the download stopped".to_owned()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use aktis_world::{BlockEntity, BlockState, Selection, Skull};
    use glam::IVec3;

    use super::*;

    /// Answers from a table and records what was asked.
    struct Fake {
        answers: Vec<(String, Vec<u8>)>,
        asked: Mutex<Vec<String>>,
    }

    impl Fetch for Fake {
        fn get(&self, url: &str) -> Result<Vec<u8>, String> {
            self.asked.lock().unwrap().push(url.to_owned());
            self.answers
                .iter()
                .find(|(u, _)| u == url)
                .map(|(_, b)| b.clone())
                .ok_or_else(|| "404".to_owned())
        }
    }

    fn png() -> Vec<u8> {
        let mut out = Vec::new();
        image::RgbaImage::new(64, 64)
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    fn textures(hash: &str) -> String {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(format!(
            r#"{{"textures":{{"SKIN":{{"url":"http://textures.minecraft.net/texture/{hash}"}}}}}}"#
        ))
    }

    fn grid(profiles: Vec<Profile>) -> BlockGrid {
        let mut grid = BlockGrid::new(Selection::new(IVec3::ZERO, IVec3::splat(15)));
        let id = grid
            .states_mut()
            .intern(BlockState::new("minecraft:player_head"))
            .unwrap();
        for (i, p) in profiles.into_iter().enumerate() {
            let pos = IVec3::new(i as i32, 0, 0);
            grid.set(pos, id);
            assert!(grid.insert_block_entity(BlockEntity {
                pos,
                id: "minecraft:skull".into(),
                kind: BlockEntityKind::Skull(Skull { profile: Some(p) }),
            }));
        }
        grid
    }

    #[test]
    fn skins_come_from_the_cache_and_downloads_only_when_on() {
        let dir = std::env::temp_dir().join(format!("aktis-skins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = grid(vec![
            // A custom head (only a textures property) and a head known by name only.
            Profile {
                textures: Some(textures("aa11")),
                ..Profile::default()
            },
            Profile {
                name: Some("Notch".into()),
                ..Profile::default()
            },
            // A name that can't be a player's is never looked up.
            Profile {
                name: Some("../x".into()),
                ..Profile::default()
            },
        ]);
        let id = "069a79f444e94726a5befca90e38aaf5";
        let fake = Fake {
            answers: vec![
                ("https://textures.minecraft.net/texture/aa11".into(), png()),
                (
                    "https://api.mojang.com/users/profiles/minecraft/notch".into(),
                    format!(r#"{{"id":"{id}","name":"Notch"}}"#).into_bytes(),
                ),
                (
                    format!("https://sessionserver.mojang.com/session/minecraft/profile/{id}"),
                    format!(
                        r#"{{"id":"{id}","properties":[{{"name":"textures","value":"{}"}}]}}"#,
                        textures("bb22")
                    )
                    .into_bytes(),
                ),
                ("https://textures.minecraft.net/texture/bb22".into(), png()),
            ],
            asked: Mutex::new(Vec::new()),
        };
        // Off and nothing cached: no requests, no skins.
        let skins = gather(&g, &[], false, Some(&dir), &fake);
        assert!(skins.is_empty());
        assert!(fake.asked.lock().unwrap().is_empty());
        // On: both skins, the name looked up, both cached.
        let skins = gather(&g, &[], true, Some(&dir), &fake);
        assert_eq!(skins.len(), 2);
        assert!(skins.image("aa11").is_some());
        assert_eq!(
            skins
                .owner(&SkinOwner::name("NOTCH"))
                .map(|t| t.hash.as_str()),
            Some("bb22")
        );
        assert!(dir.join("aa11.png").is_file() && dir.join("bb22.png").is_file());
        assert_eq!(fake.asked.lock().unwrap().len(), 4);
        // Off again: the cached custom head still shows; the name lookup isn't cached.
        fake.asked.lock().unwrap().clear();
        let skins = gather(&g, &[], false, Some(&dir), &fake);
        assert_eq!(skins.len(), 1);
        assert!(skins.image("aa11").is_some());
        assert!(fake.asked.lock().unwrap().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn bad_downloads_are_skipped() {
        let dir = std::env::temp_dir().join(format!("aktis-skins-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = grid(vec![
            Profile {
                textures: Some(textures("cc33")),
                ..Profile::default()
            },
            Profile {
                id: Some(7),
                ..Profile::default()
            },
        ]);
        let fake = Fake {
            answers: vec![(
                "https://textures.minecraft.net/texture/cc33".into(),
                b"not a png".to_vec(),
            )],
            asked: Mutex::new(Vec::new()),
        };
        let skins = gather(&g, &[], true, Some(&dir), &fake);
        assert!(skins.is_empty());
        assert!(!dir.join("cc33.png").exists());
        let asked = fake.asked.lock().unwrap();
        assert!(asked.contains(
            &"https://sessionserver.mojang.com/session/minecraft/profile/00000000000000000000000000000007"
                .to_owned()
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn players_are_looked_up_by_uuid_only_with_downloads() {
        let dir = std::env::temp_dir().join(format!("aktis-skins-pl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = grid(Vec::new());
        let id = 0x069a79f444e94726a5befca90e38aaf5_u128;
        let player = Entity {
            id: "minecraft:player".into(),
            pos: glam::DVec3::ZERO,
            rotation: [0.0; 2],
            kind: EntityKind::Player(aktis_world::PlayerData {
                id: Some(id),
                ..Default::default()
            }),
        };
        let fake = Fake {
            answers: vec![
                (
                    format!("https://sessionserver.mojang.com/session/minecraft/profile/{id:032x}"),
                    format!(
                        r#"{{"properties":[{{"name":"textures","value":"{}"}}]}}"#,
                        textures("dd44")
                    )
                    .into_bytes(),
                ),
                ("https://textures.minecraft.net/texture/dd44".into(), png()),
            ],
            asked: Mutex::new(Vec::new()),
        };
        let players = std::slice::from_ref(&player);
        assert!(gather(&g, players, false, Some(&dir), &fake).is_empty());
        assert!(fake.asked.lock().unwrap().is_empty());
        let skins = gather(&g, players, true, Some(&dir), &fake);
        assert_eq!(
            skins.owner(&SkinOwner::Id(id)).map(|t| t.hash.as_str()),
            Some("dd44")
        );
        assert!(skins.image("dd44").is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Prop skins (M17 task 4): imported into `skins/` (numbered on a clash, reused when
    /// the same), and downloaded by name only through the profile API and the texture host.
    #[test]
    fn prop_skins_import_and_download_by_name() {
        let root = std::env::temp_dir().join(format!("aktis-prop-skins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let a = png();
        assert_eq!(
            import_prop_skin(&root, "My skin!", &a).unwrap(),
            ("skins/Myskin.png".to_owned(), true),
            "a blank skin has clear arm pixels: slim"
        );
        assert_eq!(
            import_prop_skin(&root, "Myskin", &a).unwrap().0,
            "skins/Myskin.png"
        );
        let mut b = Vec::new();
        image::RgbaImage::from_pixel(64, 64, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut std::io::Cursor::new(&mut b), image::ImageFormat::Png)
            .unwrap();
        assert_eq!(
            import_prop_skin(&root, "Myskin", &b).unwrap(),
            ("skins/Myskin-2.png".to_owned(), false)
        );
        assert!(import_prop_skin(&root, "bad", b"not a png").is_err());
        let _ = std::fs::remove_dir_all(&root);

        let id = "069a79f444e94726a5befca90e38aaf5";
        let fake = Fake {
            answers: vec![
                (
                    "https://api.mojang.com/users/profiles/minecraft/Notch".into(),
                    format!(r#"{{"id":"{id}"}}"#).into_bytes(),
                ),
                (
                    format!("https://sessionserver.mojang.com/session/minecraft/profile/{id}"),
                    format!(
                        r#"{{"properties":[{{"name":"textures","value":"{}"}}]}}"#,
                        textures("ee55")
                    )
                    .into_bytes(),
                ),
                ("https://textures.minecraft.net/texture/ee55".into(), png()),
            ],
            asked: Mutex::new(Vec::new()),
        };
        let (bytes, _) = download_by_name("Notch", &fake).unwrap();
        assert_eq!(bytes, png());
        assert!(download_by_name("no such/name", &fake).is_err());
        assert!(download_by_name("Nobody", &fake).is_err());
    }
}
