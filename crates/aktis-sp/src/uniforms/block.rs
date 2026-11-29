//! Writing a program's uniform block (std140, offsets from the compiled layout).

use crate::compile::ProgramLayout;

use super::{Uniforms, Value};

/// A filled uniform block.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockData {
    /// Bytes for the block (length = the layout's block size; zero where unset).
    pub bytes: Vec<u8>,
    /// Members with no value (left at zero), by the name the pack uses.
    pub missing: Vec<String>,
    /// Members whose value didn't fit their type (left at zero).
    pub mismatched: Vec<String>,
}

/// Fills `layout`'s uniform block from `values` by name. Scalars and vectors convert
/// between float, int and bool; `bool` members (stored as `int`) get 0/1.
pub fn write_block(layout: &ProgramLayout, values: &Uniforms) -> BlockData {
    let mut bytes = vec![0u8; layout.uniform_block_size as usize];
    let mut missing = Vec::new();
    let mut mismatched = Vec::new();
    for slot in &layout.uniforms {
        let Some(value) = values.get(&slot.name) else {
            missing.push(slot.name.clone());
            continue;
        };
        let at = slot.offset as usize;
        let ok = match (slot.ty.as_str(), &slot.array, value) {
            ("mat4", None, Value::Mat4(m)) => put_f32s(&mut bytes, at, &m.to_cols_array()),
            ("mat4", Some(_), Value::Mat4Array(ms)) => {
                let n = (slot.size / 64) as usize;
                let mut ok = true;
                for (i, m) in ms.iter().take(n).enumerate() {
                    ok &= put_f32s(&mut bytes, at + i * 64, &m.to_cols_array());
                }
                ok
            }
            ("mat3", None, Value::Mat3(m)) => {
                // std140: three columns, each padded to a vec4.
                let c = m.to_cols_array();
                (0..3).all(|i| put_f32s(&mut bytes, at + i * 16, &c[i * 3..i * 3 + 3]))
            }
            (ty, None, v) => match v.components() {
                Some(c) => put_scalar_or_vector(&mut bytes, at, ty, &c),
                None => false,
            },
            _ => false,
        };
        if !ok {
            mismatched.push(slot.name.clone());
        }
    }
    BlockData {
        bytes,
        missing,
        mismatched,
    }
}

fn put_f32s(bytes: &mut [u8], at: usize, v: &[f32]) -> bool {
    let end = at + v.len() * 4;
    if end > bytes.len() {
        return false;
    }
    bytes[at..end].copy_from_slice(bytemuck::cast_slice(v));
    true
}

fn put_scalar_or_vector(bytes: &mut [u8], at: usize, ty: &str, c: &[f32]) -> bool {
    let (kind, n) = match ty {
        "float" => ('f', 1),
        "int" | "bool" => ('i', 1),
        "uint" => ('u', 1),
        t => {
            let (prefix, rest) = match t.strip_prefix("vec") {
                Some(r) => ('f', r),
                None => match (
                    t.strip_prefix("ivec"),
                    t.strip_prefix("uvec"),
                    t.strip_prefix("bvec"),
                ) {
                    (Some(r), _, _) => ('i', r),
                    (_, Some(r), _) => ('u', r),
                    (_, _, Some(r)) => ('i', r),
                    _ => return false,
                },
            };
            match rest.parse::<usize>() {
                Ok(n @ 2..=4) => (prefix, n),
                _ => return false,
            }
        }
    };
    if c.len() != n && !(c.len() == 1 && n == 1) {
        return false;
    }
    if at + n * 4 > bytes.len() {
        return false;
    }
    for (i, &x) in c.iter().enumerate() {
        let word: [u8; 4] = match kind {
            'f' => x.to_le_bytes(),
            'u' => (x.max(0.0) as u32).to_le_bytes(),
            _ => (x as i32).to_le_bytes(),
        };
        bytes[at + i * 4..at + i * 4 + 4].copy_from_slice(&word);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::UniformSlot;
    use glam::{Mat3, Mat4, Vec3};

    fn slot(name: &str, ty: &str, array: Option<&str>, offset: u32, size: u32) -> UniformSlot {
        UniformSlot {
            name: name.into(),
            member: name.into(),
            ty: ty.into(),
            array: array.map(str::to_string),
            is_bool: ty == "int" && name.starts_with('b'),
            default: None,
            offset,
            size,
        }
    }

    fn f32_at(b: &[u8], at: usize) -> f32 {
        f32::from_le_bytes(b[at..at + 4].try_into().unwrap())
    }

    fn i32_at(b: &[u8], at: usize) -> i32 {
        i32::from_le_bytes(b[at..at + 4].try_into().unwrap())
    }

    #[test]
    fn writes_std140_members_by_name() {
        let layout = ProgramLayout {
            uniforms: vec![
                slot("mvp", "mat4", None, 0, 64),
                slot("tex", "mat4", Some("8"), 64, 512),
                slot("normal", "mat3", None, 576, 48),
                slot("offset", "vec3", None, 624, 12),
                slot("width", "float", None, 636, 4),
                slot("frame", "int", None, 640, 4),
                slot("bflag", "int", None, 644, 4),
                slot("eye", "ivec2", None, 648, 8),
                slot("missing", "float", None, 656, 4),
                slot("wrong", "vec2", None, 664, 8),
            ],
            uniform_block_size: 672,
            ..Default::default()
        };
        let mut u = Uniforms::default();
        let mvp = Mat4::from_cols_array(&std::array::from_fn(|i| i as f32));
        u.set("mvp", Value::Mat4(mvp));
        let mut tex = vec![Mat4::IDENTITY; 8];
        tex[1] = Mat4::from_scale(Vec3::splat(2.0));
        u.set("tex", Value::Mat4Array(tex));
        u.set(
            "normal",
            Value::Mat3(Mat3::from_cols_array(&[
                1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0,
            ])),
        );
        u.set("offset", Value::Vec3(Vec3::new(-1.0, 2.5, 3.0)));
        u.set("width", Value::Int(1280));
        u.set("frame", Value::Float(7.9));
        u.set("bflag", Value::Bool(true));
        u.set("eye", Value::IVec2(glam::IVec2::new(16, 240)));
        u.set("wrong", Value::Vec3(Vec3::ONE));
        let b = write_block(&layout, &u);
        assert_eq!(b.bytes.len(), 672);
        assert_eq!(f32_at(&b.bytes, 4 * 5), 5.0, "column-major mat4");
        assert_eq!(f32_at(&b.bytes, 64 + 64), 2.0, "second texture matrix");
        assert_eq!(f32_at(&b.bytes, 64 + 64 + 20), 2.0);
        // mat3 columns padded to 16 bytes.
        assert_eq!(f32_at(&b.bytes, 576 + 16), 4.0);
        assert_eq!(f32_at(&b.bytes, 576 + 32 + 8), 9.0);
        assert_eq!(f32_at(&b.bytes, 628), 2.5);
        assert_eq!(f32_at(&b.bytes, 636), 1280.0, "int → float");
        assert_eq!(i32_at(&b.bytes, 640), 7, "float → int truncates");
        assert_eq!(i32_at(&b.bytes, 644), 1, "bool → int");
        assert_eq!((i32_at(&b.bytes, 648), i32_at(&b.bytes, 652)), (16, 240));
        assert_eq!(b.missing, ["missing"]);
        assert_eq!(b.mismatched, ["wrong"]);
        assert_eq!(f32_at(&b.bytes, 664), 0.0);
    }
}
