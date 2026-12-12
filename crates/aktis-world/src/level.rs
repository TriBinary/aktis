//! `level.dat`: gzip-compressed NBT with the world's name, version and spawn point.

use std::io::Read;
use std::path::Path;

use serde::Deserialize;

use crate::WorldError;

/// The parts of `level.dat` Aktis uses. Missing fields are `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LevelInfo {
    /// In-game world name (`LevelName`); falls back to the folder name.
    pub name: String,
    /// Data version (chunk format version), e.g. 5023 for 26.3.
    pub data_version: Option<i32>,
    /// Game version name, e.g. `26.3`.
    pub version_name: Option<String>,
    /// World spawn block position.
    pub spawn: Option<glam::IVec3>,
    /// Dimension of the spawn (26.x `spawn.dimension`; older saves: overworld).
    pub spawn_dimension: Option<String>,
    /// Region format (`version`): [`ANVIL`] since 1.2, [`MC_REGION`] before (not read).
    pub format_version: Option<i32>,
}

/// `version` of saves in the Anvil format (`.mca` region files, 1.2 and later).
pub const ANVIL: i32 = 19133;
/// `version` of McRegion saves (`.mcr` region files, before 1.2), which Aktis doesn't read.
pub const MC_REGION: i32 = 19132;

impl LevelInfo {
    /// Reads and decodes `level.dat`.
    pub(crate) fn read(path: &Path) -> Result<Self, WorldError> {
        let mut nbt = Vec::new();
        flate2::read::GzDecoder::new(std::fs::File::open(path)?).read_to_end(&mut nbt)?;
        let raw: RawLevel = fastnbt::from_bytes(&nbt)
            .map_err(|e| WorldError::Nbt(path.display().to_string(), e))?;
        Ok(Self::from_raw(raw.data, path))
    }

    fn from_raw(d: RawData, path: &Path) -> Self {
        let folder_name = || {
            path.parent()
                .and_then(Path::file_name)
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        // 26.x: `spawn: {pos: [I; x, y, z], dimension}`. Older: SpawnX/Y/Z.
        let (spawn, spawn_dimension) = match d.spawn {
            Some(s) if s.pos.len() == 3 => (
                Some(glam::IVec3::new(s.pos[0], s.pos[1], s.pos[2])),
                s.dimension,
            ),
            _ => match (d.spawn_x, d.spawn_y, d.spawn_z) {
                (Some(x), Some(y), Some(z)) => (
                    Some(glam::IVec3::new(x, y, z)),
                    Some("minecraft:overworld".to_owned()),
                ),
                _ => (None, None),
            },
        };
        Self {
            name: d
                .level_name
                .filter(|n| !n.is_empty())
                .unwrap_or_else(folder_name),
            data_version: d.data_version,
            version_name: d.version.and_then(|v| v.name),
            spawn,
            spawn_dimension,
            format_version: d.format_version,
        }
    }
}

#[derive(Deserialize)]
struct RawLevel {
    #[serde(rename = "Data")]
    data: RawData,
}

#[derive(Deserialize)]
struct RawData {
    #[serde(rename = "LevelName")]
    level_name: Option<String>,
    #[serde(rename = "DataVersion")]
    data_version: Option<i32>,
    #[serde(rename = "version")]
    format_version: Option<i32>,
    #[serde(rename = "Version")]
    version: Option<RawVersion>,
    spawn: Option<RawSpawn>,
    #[serde(rename = "SpawnX")]
    spawn_x: Option<i32>,
    #[serde(rename = "SpawnY")]
    spawn_y: Option<i32>,
    #[serde(rename = "SpawnZ")]
    spawn_z: Option<i32>,
}

#[derive(Deserialize)]
struct RawVersion {
    #[serde(rename = "Name")]
    name: Option<String>,
}

#[derive(Deserialize)]
struct RawSpawn {
    pos: fastnbt::IntArray,
    dimension: Option<String>,
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use fastnbt::Value;
    use std::collections::HashMap;
    use std::io::Write;

    pub(crate) fn compound(entries: Vec<(&str, Value)>) -> Value {
        Value::Compound(
            entries
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v))
                .collect::<HashMap<_, _>>(),
        )
    }

    /// Writes a gzip `level.dat` with `data` as the `Data` compound.
    pub(crate) fn write_level_dat(dir: &Path, data: Value) {
        let bytes = fastnbt::to_bytes(&compound(vec![("Data", data)])).unwrap();
        let mut gz = flate2::write::GzEncoder::new(
            std::fs::File::create(dir.join("level.dat")).unwrap(),
            flate2::Compression::fast(),
        );
        gz.write_all(&bytes).unwrap();
        gz.finish().unwrap();
    }

    fn temp(tag: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("aktis-level-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn reads_26x_level_dat() {
        let dir = temp("new");
        write_level_dat(
            &dir,
            compound(vec![
                ("LevelName", Value::String("My World".into())),
                ("DataVersion", Value::Int(5023)),
                (
                    "Version",
                    compound(vec![("Name", Value::String("26.3".into()))]),
                ),
                (
                    "spawn",
                    compound(vec![
                        (
                            "pos",
                            Value::IntArray(fastnbt::IntArray::new(vec![-480, 66, 320])),
                        ),
                        ("dimension", Value::String("minecraft:overworld".into())),
                        ("yaw", Value::Float(0.0)),
                    ]),
                ),
            ]),
        );
        let info = LevelInfo::read(&dir.join("level.dat")).unwrap();
        assert_eq!(info.name, "My World");
        assert_eq!(info.data_version, Some(5023));
        assert_eq!(info.version_name.as_deref(), Some("26.3"));
        assert_eq!(info.spawn, Some(glam::IVec3::new(-480, 66, 320)));
        assert_eq!(info.spawn_dimension.as_deref(), Some("minecraft:overworld"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reads_old_spawn_fields_and_falls_back_to_folder_name() {
        let dir = temp("old");
        write_level_dat(
            &dir,
            compound(vec![
                ("SpawnX", Value::Int(1)),
                ("SpawnY", Value::Int(70)),
                ("SpawnZ", Value::Int(-2)),
            ]),
        );
        let info = LevelInfo::read(&dir.join("level.dat")).unwrap();
        assert_eq!(info.spawn, Some(glam::IVec3::new(1, 70, -2)));
        assert_eq!(info.data_version, None);
        assert!(info.name.starts_with("aktis-level-old"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn non_gzip_level_dat_is_an_error() {
        let dir = temp("bad");
        std::fs::write(dir.join("level.dat"), b"plain").unwrap();
        assert!(LevelInfo::read(&dir.join("level.dat")).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
