//! Boxes of entity-style models (M16): the game draws block entities from boxes whose faces
//! are unwrapped from one texture in a fixed layout. Used for heads, banners and decorated
//! pots (meshed per block entity) and for chests, shulker boxes, bells, books and conduits
//! (models per block state).

use glam::{Affine3A, Quat, Vec2, Vec3};

/// Draw every face of a [`Cuboid`].
pub(crate) const ALL_FACES: u8 = 0b11_1111;
/// Every face but the bottom (parts sitting on another part).
pub(crate) const NO_BOTTOM: u8 = ALL_FACES & !(1 << 5);
/// The front face alone (in a game model, the face towards −Z).
pub(crate) const FRONT: u8 = 1;
/// The top and bottom faces (flat parts with no height).
pub(crate) const TOP_AND_BOTTOM: u8 = 0b11_0000;

/// A point of the game's y-down model space (−Z front) in cuboid space, and back.
pub(crate) fn model_point(p: Vec3) -> Vec3 {
    Vec3::new(p.x, -p.y, -p.z)
}

/// A game model part's pose (model px): moved to `offset`, turned by `rot` (radians about
/// X, Y and Z, applied X first, as the game does).
pub(crate) fn part_pose(offset: Vec3, rot: Vec3) -> Affine3A {
    Affine3A::from_rotation_translation(
        Quat::from_rotation_z(rot.z) * Quat::from_rotation_y(rot.y) * Quat::from_rotation_x(rot.x),
        offset,
    )
}

/// A textured box: geometry `min..max` (front facing +Z, y up) and where it sits in its
/// texture, box-unwrapped from texel `tex` with texel size `size` (`w`, `h`, `d`): the −X
/// side, front, +X side and back side by side, under the top and bottom. The geometry may
/// be bigger than the texel size (an inflated hat layer) or smaller (a scaled model).
/// `mirror` flips the texture left to right, as the game's mirrored parts; `faces` picks
/// faces by bit (front, back, +X, −X, top, bottom).
///
/// The game's models are y-down with the face towards −Z; such a model point `(x, y, z)` is
/// `(x, −y, −z)` here (a half turn about X, so nothing is mirrored).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Cuboid {
    pub(crate) min: Vec3,
    pub(crate) max: Vec3,
    pub(crate) tex: (f32, f32),
    pub(crate) size: (f32, f32, f32),
    pub(crate) mirror: bool,
    pub(crate) faces: u8,
}

impl Cuboid {
    pub(crate) fn new(min: Vec3, max: Vec3, tex: (f32, f32), size: (f32, f32, f32)) -> Self {
        Self {
            min,
            max,
            tex,
            size,
            mirror: false,
            faces: ALL_FACES,
        }
    }

    /// A box of a game model, given as the game gives it: corner `from` and `size` in its
    /// y-down model px, grown by `grow` on every side (its texture keeps `size`). Its corners
    /// go back to model space through [`model_point`].
    pub(crate) fn model(from: Vec3, size: Vec3, grow: f32, tex: (f32, f32)) -> Self {
        let (a, b) = (model_point(from - grow), model_point(from + size + grow));
        Self::new(a.min(b), a.max(b), tex, size.into())
    }

    pub(crate) fn mirrored(self) -> Self {
        Self {
            mirror: true,
            ..self
        }
    }

    pub(crate) fn with_faces(self, faces: u8) -> Self {
        Self { faces, ..self }
    }

    /// The box's chosen faces: corners top-left, bottom-left, bottom-right, top-right seen
    /// from outside (counter-clockwise), and the texel coordinates at those corners.
    pub(crate) fn faces(&self) -> Vec<([Vec3; 4], [Vec2; 4])> {
        let (a, b) = (self.min, self.max);
        let (u, v) = self.tex;
        let (w, h, d) = self.size;
        let p = Vec3::new;
        let (mut px, mut nx) = (
            [u + d + w, v + d, u + 2.0 * d + w, v + d + h],
            [u, v + d, u + d, v + d + h],
        );
        if self.mirror {
            std::mem::swap(&mut px, &mut nx);
        }
        let all: [([Vec3; 4], [f32; 4]); 6] = [
            (
                [
                    p(a.x, b.y, b.z),
                    p(a.x, a.y, b.z),
                    p(b.x, a.y, b.z),
                    p(b.x, b.y, b.z),
                ],
                [u + d, v + d, u + d + w, v + d + h],
            ),
            (
                [
                    p(b.x, b.y, a.z),
                    p(b.x, a.y, a.z),
                    p(a.x, a.y, a.z),
                    p(a.x, b.y, a.z),
                ],
                [u + 2.0 * d + w, v + d, u + 2.0 * d + 2.0 * w, v + d + h],
            ),
            (
                [
                    p(b.x, b.y, b.z),
                    p(b.x, a.y, b.z),
                    p(b.x, a.y, a.z),
                    p(b.x, b.y, a.z),
                ],
                px,
            ),
            (
                [
                    p(a.x, b.y, a.z),
                    p(a.x, a.y, a.z),
                    p(a.x, a.y, b.z),
                    p(a.x, b.y, b.z),
                ],
                nx,
            ),
            (
                [
                    p(a.x, b.y, a.z),
                    p(a.x, b.y, b.z),
                    p(b.x, b.y, b.z),
                    p(b.x, b.y, a.z),
                ],
                [u + d, v, u + d + w, v + d],
            ),
            (
                [
                    p(a.x, a.y, b.z),
                    p(a.x, a.y, a.z),
                    p(b.x, a.y, a.z),
                    p(b.x, a.y, b.z),
                ],
                [u + d + w, v, u + d + 2.0 * w, v + d],
            ),
        ];
        all.into_iter()
            .enumerate()
            .filter(|(i, _)| self.faces & (1 << i) != 0)
            .map(|(_, (corners, mut t))| {
                if self.mirror {
                    t.swap(0, 2);
                }
                let texels = [
                    Vec2::new(t[0], t[1]),
                    Vec2::new(t[0], t[3]),
                    Vec2::new(t[2], t[3]),
                    Vec2::new(t[2], t[1]),
                ];
                (corners, texels)
            })
            .collect()
    }
}
