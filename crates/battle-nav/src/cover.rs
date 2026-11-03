//! Cover points: where a soldier can hide from some directions and fire
//! from a peek position. Seeded from the map's Cover hints, confirmed and
//! completed by geometry tests (the nav module's work; the skeleton keeps
//! the hints as they are).

use battle_scene::{BattleScene, HintKind};
use glam::Vec3;

/// An index into [`crate::NavMesh::covers`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CoverId(pub u32);

/// How tall the cover is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoverHeight {
    /// Hides a crouched soldier (blocks at 0.9 m, open at 1.4 m): fire over it standing.
    Low,
    /// Hides a standing soldier: fire from a side peek.
    High,
}

/// One cover point.
#[derive(Debug, Clone, PartialEq)]
pub struct CoverPoint {
    /// Feet position on the floor.
    pub pos: Vec3,
    /// Horizontal unit vector pointing away from the wall, towards where
    /// the soldier stands relative to it.
    pub normal: Vec3,
    pub height: CoverHeight,
    /// Peek positions: left, right, over (Low only).
    pub peek: [Option<Vec3>; 3],
    /// Per stance (crouched, standing) and 16 sectors around (see
    /// [`sector_of`]): distance to the first bullet blocker in decimetres,
    /// 0 for open, up to 3 m.
    pub protect: [[u8; 16]; 2],
    /// The hint node it comes from (index into `BattleScene::hints`).
    pub hint: Option<u16>,
}

/// The sector (0..16) of a horizontal direction: 0 along +Z, 4 along +X.
pub fn sector_of(dir: Vec3) -> usize {
    let a = dir.x.atan2(dir.z).rem_euclid(std::f32::consts::TAU);
    ((a / std::f32::consts::TAU * 16.0).round() as usize) % 16
}

/// The Cover hints as cover points, untested (skeleton).
pub(crate) fn from_hints(scene: &BattleScene) -> Vec<CoverPoint> {
    scene
        .hints
        .iter()
        .enumerate()
        .filter(|(_, h)| h.kind == HintKind::Cover)
        .map(|(i, h)| {
            let t = h.pose.translation;
            let floor = scene.floor_below(t[0], t[2], t[1] + 0.5).unwrap_or(t[1]);
            let r = h.pose.rotation;
            // Local +Z in world space (row-major rotation).
            let facing = Vec3::new(r[0][2], 0.0, r[2][2]).normalize_or(Vec3::Z);
            CoverPoint {
                pos: Vec3::new(t[0], floor, t[2]),
                normal: facing,
                height: CoverHeight::High,
                peek: [None; 3],
                protect: [[0; 16]; 2],
                hint: u16::try_from(i).ok(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sectors_go_round() {
        assert_eq!(sector_of(Vec3::Z), 0);
        assert_eq!(sector_of(Vec3::X), 4);
        assert_eq!(sector_of(Vec3::NEG_Z), 8);
        assert_eq!(sector_of(Vec3::NEG_X), 12);
    }
}
