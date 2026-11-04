//! The build cache: `<dir>/<mission>-<hash>.bin`, where the hash covers
//! the colliders, the gameplay data the build reads, the config and
//! [`GEN_VERSION`]. Our own little-endian format; any mismatch or damage
//! means a rebuild.

use std::path::{Path, PathBuf};

use battle_scene::{BattleScene, Pose, RegionKind, Shape, Volume, VolumeShape};
use glam::Vec3;

use crate::corridor::{Corridor, Edge, Node};
use crate::cover::{CoverHeight, CoverPoint, SnipeSpot};
use crate::grid::{Grid, OffLink};
use crate::{NavConfig, NavMesh, NavReport, StepKind};

/// Bumped whenever the build or the format changes.
pub(crate) const GEN_VERSION: u32 = 1;
const MAGIC: &[u8; 8] = b"GCNAVBIN";

/// FNV-1a, 64 bits.
struct Fnv(u64);

impl Fnv {
    fn new() -> Fnv {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
    fn bytes(&mut self, b: &[u8]) {
        for &x in b {
            self.0 ^= x as u64;
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }
    fn u32(&mut self, v: u32) {
        self.bytes(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.u32(v.to_bits());
    }
    fn f32s(&mut self, v: &[f32]) {
        for &x in v {
            self.f32(x);
        }
    }
    fn str(&mut self, s: &str) {
        self.u32(s.len() as u32);
        self.bytes(s.as_bytes());
    }
    fn pose(&mut self, p: &Pose) {
        for r in &p.rotation {
            self.f32s(r);
        }
        self.f32s(&p.translation);
    }
    fn volume(&mut self, v: &Volume) {
        match v.shape {
            VolumeShape::Box { half_extents } => {
                self.u32(1);
                self.f32s(&half_extents);
            }
            VolumeShape::Sphere { radius } => {
                self.u32(2);
                self.f32(radius);
            }
            VolumeShape::Cylinder { radius, half_height } => {
                self.u32(3);
                self.f32s(&[radius, half_height]);
            }
        }
        self.pose(&v.pose);
    }
}

/// The hash of everything a build reads.
pub(crate) fn hash(scene: &BattleScene, cfg: &NavConfig) -> u64 {
    let mut h = Fnv::new();
    h.u32(GEN_VERSION);
    h.str(&scene.mission);
    h.f32s(&[
        cfg.cell,
        cfg.agent_radius,
        cfg.stand_height,
        cfg.crouch_height,
        cfg.step_height,
        cfg.max_slope_deg,
        cfg.max_drop,
        cfg.mantle_height,
        cfg.densify_spacing,
    ]);
    h.u32(cfg.max_floors as u32);
    for a in [&scene.bounds, &scene.play_area] {
        h.f32s(&a.min);
        h.f32s(&a.max);
    }
    h.u32(scene.colliders.len() as u32);
    for c in &scene.colliders {
        h.u32(u32::from(c.blocks.soldier) | u32::from(c.blocks.bullet) << 1 | u32::from(c.blocks.vehicle) << 2);
        h.pose(&c.pose);
        match &c.shape {
            Shape::TriMesh { vertices, triangles } => {
                h.u32(1);
                h.u32(vertices.len() as u32);
                for v in vertices {
                    h.f32s(v);
                }
                h.u32(triangles.len() as u32);
                for t in triangles {
                    h.u32(t[0]);
                    h.u32(t[1]);
                    h.u32(t[2]);
                }
            }
            Shape::Cuboid { half_extents } => {
                h.u32(2);
                h.f32s(half_extents);
            }
            Shape::Ball { radius } => {
                h.u32(3);
                h.f32(*radius);
            }
            Shape::Cylinder { half_height, radius } => {
                h.u32(4);
                h.f32s(&[*half_height, *radius]);
            }
            Shape::HeightField(f) => {
                h.u32(5);
                h.u32(f.columns as u32);
                h.u32(f.rows as u32);
                h.f32(f.cell);
                h.f32s(&f.min);
                h.f32s(&f.heights);
                let holes: Vec<u8> = f.holes.iter().map(|&b| b as u8).collect();
                h.bytes(&holes);
            }
        }
    }
    for b in &scene.barriers {
        h.pose(&b.pose);
        h.f32s(&b.half_extents);
        h.u32(b.classes);
    }
    for r in &scene.regions {
        h.u32(match r.kind {
            RegionKind::Capture => 1,
            RegionKind::Control => 2,
            RegionKind::Death => 3,
            RegionKind::Sound => 4,
            RegionKind::Other => 5,
        });
        h.volume(&r.volume);
    }
    for hub in &scene.nav.hubs {
        h.f32s(&hub.position);
        h.f32(hub.floor);
        h.f32(hub.radius);
    }
    for l in &scene.nav.links {
        h.u32(l.from as u32);
        h.u32(l.to as u32);
        h.u32(u32::from(l.one_way) | u32::from(l.jump) << 1 | u32::from(l.jet_jump) << 2);
    }
    for hint in &scene.hints {
        h.str(hint.kind.name());
        h.pose(&hint.pose);
    }
    for cp in &scene.command_posts {
        if let Some(v) = &cp.capture {
            h.volume(v);
        }
        for s in &cp.spawns {
            h.f32s(&s.position);
        }
    }
    h.0
}

/// The cache file of a scene and config.
pub(crate) fn file(dir: &Path, scene: &BattleScene, cfg: &NavConfig) -> PathBuf {
    let name: String =
        scene.mission.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
    dir.join(format!("{name}-{:016x}.bin", hash(scene, cfg)))
}

struct Out(Vec<u8>);

impl Out {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f64(&mut self, v: f64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn vec3(&mut self, v: Vec3) {
        self.f32(v.x);
        self.f32(v.y);
        self.f32(v.z);
    }
    fn str(&mut self, s: &str) {
        self.u32(s.len() as u32);
        self.0.extend_from_slice(s.as_bytes());
    }
    fn u32s(&mut self, v: &[u32]) {
        self.u32(v.len() as u32);
        for &x in v {
            self.u32(x);
        }
    }
    fn f32s(&mut self, v: &[f32]) {
        self.u32(v.len() as u32);
        for &x in v {
            self.f32(x);
        }
    }
    fn bytes(&mut self, v: &[u8]) {
        self.u32(v.len() as u32);
        self.0.extend_from_slice(v);
    }
    fn opt_vec3(&mut self, v: Option<Vec3>) {
        match v {
            Some(p) => {
                self.u8(1);
                self.vec3(p);
            }
            None => self.u8(0),
        }
    }
}

struct In<'a> {
    b: &'a [u8],
    at: usize,
}

type R<T> = Option<T>;

impl In<'_> {
    fn take(&mut self, n: usize) -> R<&[u8]> {
        let s = self.b.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(s)
    }
    fn u8(&mut self) -> R<u8> {
        Some(self.take(1)?[0])
    }
    fn u16(&mut self) -> R<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    fn u32(&mut self) -> R<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> R<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    fn f32(&mut self) -> R<f32> {
        Some(f32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn f64(&mut self) -> R<f64> {
        Some(f64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    fn len(&mut self) -> R<usize> {
        let n = self.u32()? as usize;
        // A length larger than the rest of the file is damage.
        (n <= self.b.len()).then_some(n)
    }
    fn vec3(&mut self) -> R<Vec3> {
        Some(Vec3::new(self.f32()?, self.f32()?, self.f32()?))
    }
    fn str(&mut self) -> R<String> {
        let n = self.len()?;
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }
    fn u32s(&mut self) -> R<Vec<u32>> {
        let n = self.len()?;
        Some(self.take(n.checked_mul(4)?)?.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect())
    }
    fn f32s(&mut self) -> R<Vec<f32>> {
        let n = self.len()?;
        Some(self.take(n.checked_mul(4)?)?.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect())
    }
    fn bytes(&mut self) -> R<Vec<u8>> {
        let n = self.len()?;
        Some(self.take(n)?.to_vec())
    }
    fn opt_vec3(&mut self) -> R<Option<Vec3>> {
        Some(if self.u8()? == 1 { Some(self.vec3()?) } else { None })
    }
}

fn kind_code(k: StepKind) -> u8 {
    match k {
        StepKind::Walk => 0,
        StepKind::Crouch => 1,
        StepKind::Jump => 2,
        StepKind::Drop => 3,
        StepKind::Mantle => 4,
    }
}

fn kind_of(c: u8) -> R<StepKind> {
    Some(match c {
        0 => StepKind::Walk,
        1 => StepKind::Crouch,
        2 => StepKind::Jump,
        3 => StepKind::Drop,
        4 => StepKind::Mantle,
        _ => return None,
    })
}

/// Serialises a navmesh.
pub(crate) fn encode(nav: &NavMesh, hash: u64) -> Vec<u8> {
    let mut o = Out(Vec::with_capacity(8 << 20));
    o.0.extend_from_slice(MAGIC);
    o.u32(GEN_VERSION);
    o.u64(hash);
    let g = &nav.grid;
    o.u32(g.nx as u32);
    o.u32(g.nz as u32);
    o.f32(g.x0);
    o.f32(g.z0);
    o.f32(g.cell);
    o.f32(g.step);
    o.u32s(&g.col_start);
    o.u32s(&g.col_of);
    o.f32s(&g.y);
    o.bytes(&g.flags);
    let nbr: Vec<u8> = g.nbr.iter().flat_map(|n| n.iter().copied()).collect();
    o.bytes(&nbr);
    o.u32(g.comp.len() as u32);
    for &c in &g.comp {
        o.u16(c);
    }
    o.u32(g.comp_count as u32);
    o.u32(g.reach.len() as u32);
    for &r in &g.reach {
        o.u64(r);
    }
    o.u32(g.off.len() as u32);
    for l in &g.off {
        o.u32(l.from);
        o.u32(l.to);
        o.u8(kind_code(l.kind));
        o.f32(l.cost);
    }
    o.u32s(&g.off_in);

    let c = &nav.corridor;
    o.u32(c.nodes.len() as u32);
    for n in &c.nodes {
        o.vec3(n.pos);
        o.u32(n.hub.map_or(u32::MAX, |h| h as u32));
        o.f32(n.radius);
        o.u32(n.cell);
    }
    for list in &c.edges {
        o.u32(list.len() as u32);
        for e in list {
            o.u32(e.to);
            o.f32(e.cost);
            o.u32s(&e.path);
        }
    }
    o.f32s(&c.dist);
    o.u32(c.next.len() as u32);
    for &x in &c.next {
        o.u16(x);
    }
    let ok: Vec<u8> = c.link_ok.iter().map(|&b| b as u8).collect();
    o.bytes(&ok);
    o.u32(c.links_disabled.len() as u32);
    for (i, why) in &c.links_disabled {
        o.u32(*i as u32);
        o.str(why);
    }
    o.u32(c.auto_nodes as u32);

    o.u32(nav.covers.len() as u32);
    for cp in &nav.covers {
        o.vec3(cp.pos);
        o.vec3(cp.normal);
        o.u8(matches!(cp.height, CoverHeight::High) as u8);
        for p in cp.peek {
            o.opt_vec3(p);
        }
        for row in &cp.protect {
            o.0.extend_from_slice(row);
        }
        o.u32(cp.hint.map_or(u32::MAX, |h| h as u32));
    }
    o.u32(nav.snipes.len() as u32);
    for s in &nav.snipes {
        o.vec3(s.pos);
        o.vec3(s.facing);
        o.u16(s.hint);
    }

    let r = &nav.report;
    for v in [
        r.walkable_cells,
        r.components,
        r.hubs_snapped,
        r.links_valid,
        r.auto_nodes,
        r.cover_points,
        r.corridor_nodes,
        r.corridor_edges,
        r.drops,
        r.mantles,
        r.jumps,
        r.cells_dropped,
        r.components_dropped,
        r.cover_hints,
        r.cover_hints_confirmed,
        r.barriers,
        r.barrier_cells,
        r.spawns_isolated,
    ] {
        o.u32(v as u32);
    }
    o.u32(r.hubs_failed.len() as u32);
    for (i, why) in &r.hubs_failed {
        o.u32(*i as u32);
        o.str(why);
    }
    o.f64(r.build_ms);
    o.0
}

/// Reads a navmesh written by [`encode`] for this hash.
pub(crate) fn decode(bytes: &[u8], hash: u64, cfg: &NavConfig) -> Option<NavMesh> {
    let mut i = In { b: bytes, at: 0 };
    if i.take(8)? != MAGIC || i.u32()? != GEN_VERSION || i.u64()? != hash {
        return None;
    }
    let mut g = Grid { nx: i.u32()? as usize, nz: i.u32()? as usize, x0: i.f32()?, z0: i.f32()?, ..Default::default() };
    g.cell = i.f32()?;
    g.step = i.f32()?;
    g.col_start = i.u32s()?;
    g.col_of = i.u32s()?;
    g.y = i.f32s()?;
    g.flags = i.bytes()?;
    let nbr = i.bytes()?;
    g.nbr = nbr.as_chunks::<8>().0.to_vec();
    let n = i.len()?;
    g.comp = (0..n).map(|_| i.u16()).collect::<Option<_>>()?;
    g.comp_count = i.u32()? as usize;
    let n = i.len()?;
    g.reach = (0..n).map(|_| i.u64()).collect::<Option<_>>()?;
    let n = i.len()?;
    g.off = (0..n)
        .map(|_| Some(OffLink { from: i.u32()?, to: i.u32()?, kind: kind_of(i.u8()?)?, cost: i.f32()? }))
        .collect::<Option<_>>()?;
    g.off_in = i.u32s()?;
    let cells = g.y.len();
    let valid = g.col_start.len() == g.nx * g.nz + 1
        && g.col_of.len() == cells
        && g.flags.len() == cells
        && g.nbr.len() == cells
        && g.comp.len() == cells
        && g.col_start.last().is_some_and(|&l| l as usize == cells)
        && g.off.iter().all(|l| (l.from as usize) < cells && (l.to as usize) < cells)
        && g.off_in.iter().all(|&k| (k as usize) < g.off.len());
    if !valid {
        return None;
    }

    let mut c = Corridor::default();
    let n = i.len()?;
    for _ in 0..n {
        let pos = i.vec3()?;
        let hub = i.u32()?;
        let radius = i.f32()?;
        let cell = i.u32()?;
        if cell as usize >= cells {
            return None;
        }
        c.nodes.push(Node { pos, hub: (hub != u32::MAX).then_some(hub as usize), radius, cell });
    }
    for _ in 0..n {
        let k = i.len()?;
        let mut list = Vec::with_capacity(k);
        for _ in 0..k {
            let e = Edge { to: i.u32()?, cost: i.f32()?, path: i.u32s()? };
            if e.to as usize >= n || e.path.iter().any(|&p| p as usize >= cells) {
                return None;
            }
            list.push(e);
        }
        c.edges.push(list);
    }
    c.dist = i.f32s()?;
    let k = i.len()?;
    c.next = (0..k).map(|_| i.u16()).collect::<Option<_>>()?;
    if c.dist.len() != n * n || c.next.len() != n * n {
        return None;
    }
    c.link_ok = i.bytes()?.into_iter().map(|b| b != 0).collect();
    let k = i.len()?;
    c.links_disabled = (0..k).map(|_| Some((i.u32()? as usize, i.str()?))).collect::<Option<_>>()?;
    c.auto_nodes = i.u32()? as usize;

    let k = i.len()?;
    let mut covers = Vec::with_capacity(k);
    for _ in 0..k {
        let pos = i.vec3()?;
        let normal = i.vec3()?;
        let height = if i.u8()? == 1 { CoverHeight::High } else { CoverHeight::Low };
        let peek = [i.opt_vec3()?, i.opt_vec3()?, i.opt_vec3()?];
        let mut protect = [[0u8; 16]; 2];
        for row in &mut protect {
            row.copy_from_slice(i.take(16)?);
        }
        let hint = i.u32()?;
        covers.push(CoverPoint { pos, normal, height, peek, protect, hint: u16::try_from(hint).ok() });
    }
    let k = i.len()?;
    let snipes = (0..k)
        .map(|_| Some(SnipeSpot { pos: i.vec3()?, facing: i.vec3()?, hint: i.u16()? }))
        .collect::<Option<Vec<_>>>()?;

    let mut v = [0usize; 18];
    for x in &mut v {
        *x = i.u32()? as usize;
    }
    let k = i.len()?;
    let hubs_failed = (0..k).map(|_| Some((i.u32()? as usize, i.str()?))).collect::<Option<_>>()?;
    let build_ms = i.f64()?;
    let report = NavReport {
        walkable_cells: v[0],
        components: v[1],
        hubs_snapped: v[2],
        hubs_failed,
        links_valid: v[3],
        links_disabled: c.links_disabled.clone(),
        auto_nodes: v[4],
        cover_points: v[5],
        build_ms,
        cached: true,
        corridor_nodes: v[6],
        corridor_edges: v[7],
        drops: v[8],
        mantles: v[9],
        jumps: v[10],
        cells_dropped: v[11],
        components_dropped: v[12],
        cover_hints: v[13],
        cover_hints_confirmed: v[14],
        barriers: v[15],
        barrier_cells: v[16],
        spawns_isolated: v[17],
        cache_file: None,
    };
    Some(NavMesh::assemble(cfg.clone(), g, c, covers, snipes, report))
}
