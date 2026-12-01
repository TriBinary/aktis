//! Reading entities from the entity region files (`entities/r.X.Z.mca`, 1.17+).
//!
//! Only the entity types whose look is data-driven are kept (M4): paintings, item frames,
//! glow item frames, block displays and item displays. Others (mobs, armor stands, …) are
//! counted and skipped; their geometry lives in game code (CLAUDE.md rule 5, M4 decision).
//!
//! Each chunk's NBT is `{DataVersion, Position: [I; x, z], Entities: [...]}`; entities are
//! parsed from generic NBT values so key spellings from before and after the 1.21.5 / 26.x
//! renames both work (`block_pos` or `TileX/Y/Z`, `facing` or `Facing`, block states as
//! `{Name, Properties}` or `{id, properties}`). Riders (`Passengers`) are included.

use std::collections::BTreeMap;
use std::fs::File;
use std::path::Path;

use aktis_assets::Direction;
use fastnbt::Value;
use glam::{DVec3, IVec3, Mat4, Quat, Vec3, Vec4};

use crate::{BlockState, Selection, WorldError};

/// An entity Aktis can draw.
#[derive(Debug, Clone, PartialEq)]
pub struct Entity {
    /// Entity type id, e.g. `minecraft:painting`.
    pub id: String,
    /// Position (`Pos`) in world coordinates.
    pub pos: DVec3,
    /// `Rotation`: yaw and pitch in degrees (Minecraft convention, see `aktis_scene::Camera`).
    pub rotation: [f32; 2],
    /// Type-specific data.
    pub kind: EntityKind,
}

/// The data of each supported entity type.
#[derive(Debug, Clone, PartialEq)]
pub enum EntityKind {
    /// `minecraft:painting`.
    Painting(Painting),
    /// `minecraft:item_frame` and `minecraft:glow_item_frame`.
    ItemFrame(ItemFrame),
    /// `minecraft:block_display`.
    BlockDisplay(BlockDisplay),
    /// `minecraft:item_display`.
    ItemDisplay(ItemDisplay),
}

/// A painting.
#[derive(Debug, Clone, PartialEq)]
pub struct Painting {
    /// Painting variant id (`variant`), e.g. `minecraft:kebab`; `None` if missing or inline.
    pub variant: Option<String>,
    /// Direction the painting faces (out of the wall).
    pub facing: Direction,
    /// The block the painting hangs in (its anchor).
    pub block_pos: IVec3,
}

/// An item frame.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemFrame {
    /// A glow item frame.
    pub glow: bool,
    /// Direction the frame faces (out of the block it's attached to).
    pub facing: Direction,
    /// The block the frame occupies.
    pub block_pos: IVec3,
    /// The framed item, if any.
    pub item: Option<ItemStack>,
    /// Item rotation in 45° steps, 0–7.
    pub item_rotation: u8,
    /// The frame itself is invisible (only the item shows).
    pub invisible: bool,
}

/// An item (id and count only; components are not read yet).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemStack {
    /// Item id, e.g. `minecraft:diamond_sword`.
    pub id: String,
    /// Stack size.
    pub count: i32,
}

/// A block display.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockDisplay {
    /// The displayed block state.
    pub state: BlockState,
    /// Transform and billboard.
    pub display: Display,
}

/// An item display.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemDisplay {
    /// The displayed item, if any.
    pub item: Option<ItemStack>,
    /// `item_display` context: `none`, `fixed`, `ground`, `gui`, `head`, … (default `none`).
    pub mode: String,
    /// Transform and billboard.
    pub display: Display,
}

/// What display entities share.
#[derive(Debug, Clone, PartialEq)]
pub struct Display {
    /// `transformation` as one matrix (translation · left rotation · scale · right rotation,
    /// or the stored 4×4 matrix), applied in the entity's own frame after `Rotation`.
    pub transformation: Mat4,
    /// How the display turns towards the camera.
    pub billboard: Billboard,
}

/// Display entity billboard mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Billboard {
    /// Keeps its rotation (`fixed`, the default).
    #[default]
    Fixed,
    /// Turns around the vertical axis towards the camera.
    Vertical,
    /// Tilts around the horizontal axis towards the camera.
    Horizontal,
    /// Always faces the camera.
    Center,
}

/// What happened while reading entities.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EntityStats {
    /// Entity chunks read.
    pub chunks: usize,
    /// Entity chunks that failed to read or decode (logged).
    pub failed_chunks: usize,
    /// Entities kept (supported types inside the selection).
    pub kept: usize,
    /// Entities of other types (mobs, armor stands, …), skipped.
    pub skipped: usize,
    /// Supported entities whose data couldn't be read (logged), skipped.
    pub invalid: usize,
}

/// Reads the supported entities inside `selection` from the entity region files in `dir`.
/// A missing folder or region file just means no entities.
pub(crate) fn load(
    dir: &Path,
    selection: &Selection,
) -> Result<(Vec<Entity>, EntityStats), WorldError> {
    let mut by_region: BTreeMap<(i32, i32), Vec<(i32, i32)>> = BTreeMap::new();
    for (cx, cz) in selection.chunks() {
        by_region
            .entry((cx.div_euclid(32), cz.div_euclid(32)))
            .or_default()
            .push((cx, cz));
    }
    let mut entities = Vec::new();
    let mut stats = EntityStats::default();
    for ((rx, rz), chunks) in by_region {
        let path = dir.join(format!("r.{rx}.{rz}.mca"));
        let mut region = match File::open(&path) {
            Ok(f) => match fastanvil::Region::from_stream(f) {
                Ok(r) => r,
                Err(e) => {
                    log::warn!("{}: {e}", path.display());
                    stats.failed_chunks += chunks.len();
                    continue;
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        for (cx, cz) in chunks {
            let bytes =
                match region.read_chunk(cx.rem_euclid(32) as usize, cz.rem_euclid(32) as usize) {
                    Ok(Some(b)) => b,
                    Ok(None) => continue,
                    Err(e) => {
                        log::warn!("entity chunk {cx},{cz} in {}: {e}", path.display());
                        stats.failed_chunks += 1;
                        continue;
                    }
                };
            let root: Value = match fastnbt::from_bytes(&bytes) {
                Ok(v) => v,
                Err(e) => {
                    log::warn!("entity chunk {cx},{cz}: bad NBT: {e}");
                    stats.failed_chunks += 1;
                    continue;
                }
            };
            stats.chunks += 1;
            if let Some(Value::List(list)) = get(&root, &["Entities"]) {
                for e in list {
                    collect(e, selection, &mut entities, &mut stats);
                }
            }
        }
    }
    log::info!(
        "entities: {} kept, {} other types skipped, {} invalid, {} chunks ({} failed)",
        stats.kept,
        stats.skipped,
        stats.invalid,
        stats.chunks,
        stats.failed_chunks
    );
    Ok((entities, stats))
}

/// Adds `nbt` (and its passengers) to `out` if supported and inside `selection`.
fn collect(nbt: &Value, selection: &Selection, out: &mut Vec<Entity>, stats: &mut EntityStats) {
    if let Some(Value::List(riders)) = get(nbt, &["Passengers"]) {
        for r in riders {
            collect(r, selection, out, stats);
        }
    }
    let Some(id) = string(nbt, &["id"]) else {
        stats.invalid += 1;
        return;
    };
    if !is_supported(&id) {
        stats.skipped += 1;
        return;
    }
    match parse_entity(&id, nbt) {
        Some(e) => {
            if selection.contains(e.pos.floor().as_ivec3()) {
                stats.kept += 1;
                out.push(e);
            }
        }
        None => {
            log::warn!("entity {id}: unreadable data, skipped");
            stats.invalid += 1;
        }
    }
}

fn is_supported(id: &str) -> bool {
    matches!(
        id.strip_prefix("minecraft:").unwrap_or(id),
        "painting" | "item_frame" | "glow_item_frame" | "block_display" | "item_display"
    )
}

/// Parses one supported entity; `None` if required data is missing.
pub(crate) fn parse_entity(id: &str, nbt: &Value) -> Option<Entity> {
    let pos = doubles(get(nbt, &["Pos"])?, 3)?;
    let pos = DVec3::new(pos[0], pos[1], pos[2]);
    let rotation = match get(nbt, &["Rotation"]).and_then(|v| floats(v, 2)) {
        Some(r) => [r[0], r[1]],
        None => [0.0, 0.0],
    };
    let short = id.strip_prefix("minecraft:").unwrap_or(id);
    let kind = match short {
        "painting" => EntityKind::Painting(Painting {
            variant: string(nbt, &["variant", "Variant", "Motive"]),
            facing: horizontal_facing(int(nbt, &["facing", "Facing"])?)?,
            block_pos: block_pos(nbt).unwrap_or_else(|| pos.floor().as_ivec3()),
        }),
        "item_frame" | "glow_item_frame" => EntityKind::ItemFrame(ItemFrame {
            glow: short == "glow_item_frame",
            facing: facing_3d(int(nbt, &["Facing", "facing"])?)?,
            block_pos: block_pos(nbt).unwrap_or_else(|| pos.floor().as_ivec3()),
            item: get(nbt, &["Item"]).and_then(item_stack),
            item_rotation: int(nbt, &["ItemRotation"]).unwrap_or(0).rem_euclid(8) as u8,
            invisible: int(nbt, &["Invisible"]).unwrap_or(0) != 0,
        }),
        "block_display" => EntityKind::BlockDisplay(BlockDisplay {
            state: block_state(get(nbt, &["block_state"])?)?,
            display: display(nbt),
        }),
        "item_display" => EntityKind::ItemDisplay(ItemDisplay {
            item: get(nbt, &["item"]).and_then(item_stack),
            mode: string(nbt, &["item_display"]).unwrap_or_else(|| "none".to_owned()),
            display: display(nbt),
        }),
        _ => return None,
    };
    Some(Entity {
        id: format!("minecraft:{short}"),
        pos,
        rotation,
        kind,
    })
}

/// The first of `keys` present in compound `v`.
fn get<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    let Value::Compound(map) = v else { return None };
    keys.iter().find_map(|k| map.get(*k))
}

fn string(v: &Value, keys: &[&str]) -> Option<String> {
    match get(v, keys)? {
        Value::String(s) => Some(s.clone()),
        _ => None,
    }
}

/// An integer of any NBT width.
fn int(v: &Value, keys: &[&str]) -> Option<i64> {
    as_int(get(v, keys)?)
}

fn as_int(v: &Value) -> Option<i64> {
    match v {
        Value::Byte(x) => Some(i64::from(*x)),
        Value::Short(x) => Some(i64::from(*x)),
        Value::Int(x) => Some(i64::from(*x)),
        Value::Long(x) => Some(*x),
        _ => None,
    }
}

fn as_float(v: &Value) -> Option<f64> {
    match v {
        Value::Float(x) => Some(f64::from(*x)),
        Value::Double(x) => Some(*x),
        other => as_int(other).map(|x| x as f64),
    }
}

/// A list of exactly `n` numbers.
fn doubles(v: &Value, n: usize) -> Option<Vec<f64>> {
    let Value::List(items) = v else { return None };
    (items.len() == n)
        .then(|| items.iter().map(as_float).collect::<Option<Vec<_>>>())
        .flatten()
}

fn floats(v: &Value, n: usize) -> Option<Vec<f32>> {
    doubles(v, n).map(|d| d.into_iter().map(|x| x as f32).collect())
}

/// `block_pos: [I; x, y, z]` (1.21.5+) or `TileX/TileY/TileZ`.
fn block_pos(v: &Value) -> Option<IVec3> {
    if let Some(Value::IntArray(a)) = get(v, &["block_pos"])
        && a.len() == 3
    {
        return Some(IVec3::new(a[0], a[1], a[2]));
    }
    Some(IVec3::new(
        int(v, &["TileX"])? as i32,
        int(v, &["TileY"])? as i32,
        int(v, &["TileZ"])? as i32,
    ))
}

/// Horizontal facing byte (paintings): 0 south, 1 west, 2 north, 3 east.
fn horizontal_facing(b: i64) -> Option<Direction> {
    Some(match b {
        0 => Direction::South,
        1 => Direction::West,
        2 => Direction::North,
        3 => Direction::East,
        _ => return None,
    })
}

/// 3D facing byte (item frames): 0 down, 1 up, 2 north, 3 south, 4 west, 5 east.
fn facing_3d(b: i64) -> Option<Direction> {
    Some(match b {
        0 => Direction::Down,
        1 => Direction::Up,
        2 => Direction::North,
        3 => Direction::South,
        4 => Direction::West,
        5 => Direction::East,
        _ => return None,
    })
}

/// `{id, count}` (1.20.5+) or `{id, Count}`; `None` for air or an empty compound.
fn item_stack(v: &Value) -> Option<ItemStack> {
    let id = string(v, &["id"])?;
    if id == "minecraft:air" || id.is_empty() {
        return None;
    }
    let count = int(v, &["count", "Count"]).unwrap_or(1) as i32;
    Some(ItemStack { id, count })
}

/// `{Name, Properties}` or `{id, properties}`.
fn block_state(v: &Value) -> Option<BlockState> {
    let name = string(v, &["Name", "id"])?;
    let mut state = BlockState::new(name);
    if let Some(Value::Compound(props)) = get(v, &["Properties", "properties"]) {
        for (k, val) in props {
            if let Value::String(s) = val {
                state = state.with(k.clone(), s.clone());
            }
        }
    }
    Some(state)
}

fn display(nbt: &Value) -> Display {
    Display {
        transformation: get(nbt, &["transformation"])
            .and_then(transformation)
            .unwrap_or(Mat4::IDENTITY),
        billboard: match string(nbt, &["billboard"]).as_deref() {
            Some("vertical") => Billboard::Vertical,
            Some("horizontal") => Billboard::Horizontal,
            Some("center") => Billboard::Center,
            _ => Billboard::Fixed,
        },
    }
}

/// `transformation`: a list of 16 floats (row-major 4×4) or `{translation, left_rotation,
/// scale, right_rotation}` → translation · left · scale · right.
fn transformation(v: &Value) -> Option<Mat4> {
    if let Some(m) = floats(v, 16) {
        let rows = |r: usize| Vec4::new(m[4 * r], m[4 * r + 1], m[4 * r + 2], m[4 * r + 3]);
        return Some(Mat4::from_cols(rows(0), rows(1), rows(2), rows(3)).transpose());
    }
    let vec3 = |key: &str, default: Vec3| {
        get(v, &[key])
            .and_then(|x| floats(x, 3))
            .map_or(default, |f| Vec3::new(f[0], f[1], f[2]))
    };
    let translation = vec3("translation", Vec3::ZERO);
    let scale = vec3("scale", Vec3::ONE);
    let left = get(v, &["left_rotation"]).map_or(Some(Quat::IDENTITY), rotation)?;
    let right = get(v, &["right_rotation"]).map_or(Some(Quat::IDENTITY), rotation)?;
    Some(
        Mat4::from_translation(translation)
            * Mat4::from_quat(left)
            * Mat4::from_scale(scale)
            * Mat4::from_quat(right),
    )
}

/// A rotation as a quaternion list `[x, y, z, w]` or `{angle, axis: [x, y, z]}` (radians).
fn rotation(v: &Value) -> Option<Quat> {
    if let Some(q) = floats(v, 4) {
        return Some(Quat::from_xyzw(q[0], q[1], q[2], q[3]).normalize());
    }
    let angle = as_float(get(v, &["angle"])?)? as f32;
    let axis = floats(get(v, &["axis"])?, 3)?;
    let axis = Vec3::new(axis[0], axis[1], axis[2]).try_normalize()?;
    Some(Quat::from_axis_angle(axis, angle))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::level::tests::compound;
    use fastnbt::IntArray;

    pub(crate) fn s(v: &str) -> Value {
        Value::String(v.into())
    }

    pub(crate) fn pos(x: f64, y: f64, z: f64) -> Value {
        Value::List(vec![Value::Double(x), Value::Double(y), Value::Double(z)])
    }

    fn floats_v(f: &[f32]) -> Value {
        Value::List(f.iter().map(|&x| Value::Float(x)).collect())
    }

    #[test]
    fn paintings_in_old_and_new_forms() {
        let new = compound(vec![
            ("id", s("minecraft:painting")),
            ("Pos", pos(10.5, 65.5, -3.03)),
            ("Rotation", floats_v(&[180.0, 0.0])),
            ("facing", Value::Byte(2)),
            ("variant", s("minecraft:kebab")),
            (
                "block_pos",
                Value::IntArray(IntArray::new(vec![10, 65, -3])),
            ),
        ]);
        let e = parse_entity("minecraft:painting", &new).unwrap();
        assert_eq!(e.pos, DVec3::new(10.5, 65.5, -3.03));
        assert_eq!(e.rotation, [180.0, 0.0]);
        assert_eq!(
            e.kind,
            EntityKind::Painting(Painting {
                variant: Some("minecraft:kebab".into()),
                facing: Direction::North,
                block_pos: IVec3::new(10, 65, -3),
            })
        );
        let old = compound(vec![
            ("id", s("minecraft:painting")),
            ("Pos", pos(1.0, 2.0, 3.0)),
            ("Facing", Value::Byte(3)),
            ("Motive", s("minecraft:wasteland")),
            ("TileX", Value::Int(4)),
            ("TileY", Value::Int(5)),
            ("TileZ", Value::Int(6)),
        ]);
        let EntityKind::Painting(p) = parse_entity("minecraft:painting", &old).unwrap().kind else {
            panic!("not a painting");
        };
        assert_eq!(
            (p.facing, p.block_pos, p.variant.as_deref()),
            (
                Direction::East,
                IVec3::new(4, 5, 6),
                Some("minecraft:wasteland")
            )
        );
        // Without a facing it can't be placed.
        let broken = compound(vec![("Pos", pos(0.0, 0.0, 0.0))]);
        assert!(parse_entity("minecraft:painting", &broken).is_none());
    }

    #[test]
    fn item_frames_with_items() {
        let frame = compound(vec![
            ("id", s("minecraft:glow_item_frame")),
            ("Pos", pos(0.5, 70.5, 0.97)),
            ("Facing", Value::Byte(2)),
            ("ItemRotation", Value::Byte(3)),
            (
                "Item",
                compound(vec![
                    ("id", s("minecraft:diamond")),
                    ("count", Value::Int(1)),
                ]),
            ),
            ("Invisible", Value::Byte(1)),
        ]);
        let e = parse_entity("minecraft:glow_item_frame", &frame).unwrap();
        assert_eq!(
            e.kind,
            EntityKind::ItemFrame(ItemFrame {
                glow: true,
                facing: Direction::North,
                block_pos: IVec3::new(0, 70, 0),
                item: Some(ItemStack {
                    id: "minecraft:diamond".into(),
                    count: 1
                }),
                item_rotation: 3,
                invisible: true,
            })
        );
        let empty = compound(vec![
            ("Pos", pos(0.5, 70.5, 0.5)),
            ("Facing", Value::Byte(1)),
            ("Item", compound(vec![])),
        ]);
        let EntityKind::ItemFrame(f) = parse_entity("minecraft:item_frame", &empty).unwrap().kind
        else {
            panic!()
        };
        assert_eq!(
            (f.glow, f.facing, f.item, f.invisible),
            (false, Direction::Up, None, false)
        );
    }

    #[test]
    fn display_entities_and_transformations() {
        let block = compound(vec![
            ("Pos", pos(3.0, 64.0, 3.0)),
            ("Rotation", floats_v(&[45.0, 0.0])),
            (
                "block_state",
                compound(vec![
                    ("Name", s("minecraft:oak_stairs")),
                    ("Properties", compound(vec![("facing", s("east"))])),
                ]),
            ),
            (
                "transformation",
                compound(vec![
                    ("translation", floats_v(&[-0.5, 0.0, -0.5])),
                    ("left_rotation", floats_v(&[0.0, 0.0, 0.0, 1.0])),
                    ("scale", floats_v(&[2.0, 1.0, 1.0])),
                    (
                        "right_rotation",
                        compound(vec![
                            ("angle", Value::Float(std::f32::consts::FRAC_PI_2)),
                            ("axis", floats_v(&[0.0, 1.0, 0.0])),
                        ]),
                    ),
                ]),
            ),
            ("billboard", s("center")),
        ]);
        let e = parse_entity("minecraft:block_display", &block).unwrap();
        let EntityKind::BlockDisplay(d) = e.kind else {
            panic!()
        };
        assert_eq!(
            d.state,
            BlockState::new("minecraft:oak_stairs").with("facing", "east")
        );
        assert_eq!(d.display.billboard, Billboard::Center);
        // T · L · S · R: x → (rotate 90° about y) → −z → scale x only → −z → translate.
        let p = d.display.transformation.transform_point3(Vec3::X);
        assert!((p - Vec3::new(-0.5, 0.0, -1.5)).length() < 1e-5, "{p}");

        // 26.x-style block state and a row-major matrix (a translation by (1, 2, 3)).
        let matrix = floats_v(&[
            1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 2.0, 0.0, 0.0, 1.0, 3.0, 0.0, 0.0, 0.0, 1.0,
        ]);
        let new = compound(vec![
            ("Pos", pos(0.0, 0.0, 0.0)),
            (
                "block_state",
                compound(vec![
                    ("id", s("minecraft:stone")),
                    ("properties", compound(vec![])),
                ]),
            ),
            ("transformation", matrix),
        ]);
        let EntityKind::BlockDisplay(d) = parse_entity("block_display", &new).unwrap().kind else {
            panic!()
        };
        assert_eq!(d.state, BlockState::new("minecraft:stone"));
        assert_eq!(
            d.display.transformation.transform_point3(Vec3::ZERO),
            Vec3::new(1.0, 2.0, 3.0)
        );

        let item = compound(vec![
            ("Pos", pos(0.0, 0.0, 0.0)),
            (
                "item",
                compound(vec![("id", s("minecraft:apple")), ("count", Value::Int(1))]),
            ),
            ("item_display", s("fixed")),
        ]);
        let EntityKind::ItemDisplay(d) =
            parse_entity("minecraft:item_display", &item).unwrap().kind
        else {
            panic!()
        };
        assert_eq!(d.item.unwrap().id, "minecraft:apple");
        assert_eq!(d.mode, "fixed");
        assert_eq!(d.display.transformation, Mat4::IDENTITY);
        assert_eq!(d.display.billboard, Billboard::Fixed);
    }

    #[test]
    fn loads_supported_entities_inside_the_selection() {
        use crate::load::tests::{make_world, write_region};
        use crate::{Dimension, World};
        let root = make_world("entities");
        let frame = compound(vec![
            ("id", s("minecraft:item_frame")),
            ("Pos", pos(2.5, 3.5, 4.03)),
            ("Facing", Value::Byte(3)),
        ]);
        let display = compound(vec![
            ("id", s("minecraft:block_display")),
            ("Pos", pos(5.0, 2.0, 5.0)),
            (
                "block_state",
                compound(vec![("Name", s("minecraft:glowstone"))]),
            ),
        ]);
        // A mob carrying the display (riders are read too), a mob alone, a painting outside
        // the selection (y 200), an item display without its required data still loads.
        let zombie = compound(vec![
            ("id", s("minecraft:zombie")),
            ("Pos", pos(5.0, 1.0, 5.0)),
            ("Passengers", Value::List(vec![display])),
        ]);
        let high = compound(vec![
            ("id", s("minecraft:painting")),
            ("Pos", pos(1.0, 200.0, 1.0)),
            ("facing", Value::Byte(0)),
        ]);
        let no_pos = compound(vec![("id", s("minecraft:painting"))]);
        let chunk = |entities: Vec<Value>| {
            fastnbt::to_bytes(&compound(vec![
                ("DataVersion", Value::Int(5023)),
                ("Position", Value::IntArray(IntArray::new(vec![0, 0]))),
                ("Entities", Value::List(entities)),
            ]))
            .unwrap()
        };
        let dir = root.join("dimensions/minecraft/overworld/entities");
        write_region(
            &dir,
            0,
            0,
            &[
                ((0, 0), chunk(vec![frame, zombie, high, no_pos])),
                ((1, 0), b"not nbt".to_vec()),
            ],
        );
        let world = World::open(&root).unwrap();
        assert_eq!(world.entity_dir(Dimension::Overworld), Some(dir.clone()));
        let sel = Selection::new(IVec3::new(-16, -64, -16), IVec3::new(31, 100, 15));
        let (entities, stats) = world.load_entities(Dimension::Overworld, &sel).unwrap();
        let ids: Vec<&str> = entities.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["minecraft:item_frame", "minecraft:block_display"]);
        assert_eq!(
            stats,
            EntityStats {
                chunks: 1,
                failed_chunks: 1,
                kept: 2,
                skipped: 1,
                invalid: 1,
            }
        );
        let EntityKind::BlockDisplay(d) = &entities[1].kind else {
            panic!()
        };
        assert_eq!(d.state, BlockState::new("minecraft:glowstone"));

        // Another dimension without an entity folder has none.
        let (none, stats) = world
            .load_entities(Dimension::Nether, &sel)
            .unwrap_or_default();
        assert!(none.is_empty() && stats == EntityStats::default());
        let _ = std::fs::remove_dir_all(&root);
    }
}
