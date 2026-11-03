//! `plan`: the AI planning graph. Hubs are circular areas bots route
//! between; connections join two hubs and say which unit classes may use
//! them. Each hub also carries precomputed routing tables.
//!
//! ```text
//! plan
//!   INFO  u16 hub count H, u16 connection count C, u16 layer count (always 5)
//!   NODE  H hubs, variable size:
//!           char[16] name, f32x3 position, f32 radius,
//!           u8[8] connection indices (0xFF = unused; used ones come first),
//!           u8[5] table count per layer,
//!           sum(counts) tables of H bytes (layer 0's tables first)
//!   ARCS  C connections, 26 bytes each:
//!           char[16] name, u8 start hub, u8 end hub,
//!           u32 class flags (CLASS_*), u32 attribute flags (ATTR_*)
//! ```
//!
//! Layer `k` of the routing tables matches class flag bit `k` (soldier,
//! hover, small, medium, huge; flyers do not route): a hub has tables in a
//! layer exactly when one of its connections carries that bit, over every
//! retail plan. A table byte is a choice for one destination hub: the low 3
//! bits are a slot in the hub's connection list (always below the number of
//! used slots in retail data) and the high 5 bits look like a weight (31 on
//! most first-choice entries); 0 means no entry. The first table of a layer
//! is the preferred next hop, later ones alternatives. The game uses them to
//! route without a search; a remake can just as well run A* on the graph.

use ucfb::Chunk;

use super::{Error, Result};

/// Connection class flags (`ARCS` word 1). Names follow the editor's filter
/// order; the bit-to-layer link is verified, the names are not.
pub const CLASS_SOLDIER: u32 = 1;
pub const CLASS_HOVER: u32 = 2;
pub const CLASS_SMALL: u32 = 4;
pub const CLASS_MEDIUM: u32 = 8;
pub const CLASS_HUGE: u32 = 16;
pub const CLASS_FLYER: u32 = 32;

/// Connection attribute flags (`ARCS` word 2). Only these three bits occur;
/// the names are the editor's connection options in their usual order and
/// are not verified.
pub const ATTR_ONE_WAY: u32 = 1;
pub const ATTR_JUMP: u32 = 2;
pub const ATTR_JET_JUMP: u32 = 4;

/// Routing table layers (`INFO` word 2).
pub const LAYERS: usize = 5;

/// One routing choice from a hub's tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Branch {
    /// Index into [`Hub::connections`].
    pub slot: u8,
    /// High 5 bits of the table byte.
    pub weight: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hub {
    pub name: String,
    /// Right-handed, +Y up.
    pub position: [f32; 3],
    pub radius: f32,
    /// Connection indices into [`Plan::connections`], in slot order.
    pub connections: Vec<u8>,
    /// Number of routing tables per layer.
    pub table_counts: [u8; LAYERS],
    /// The tables, `hub_count` bytes each, layer by layer.
    pub tables: Vec<u8>,
}

impl Hub {
    /// Routing choice `table` (0 = preferred) of `layer` toward hub `dest`.
    /// `None` when out of range or when the byte is 0 (no entry).
    pub fn branch(&self, hub_count: usize, layer: usize, table: usize, dest: usize) -> Option<Branch> {
        if layer >= LAYERS || table >= usize::from(self.table_counts[layer]) || dest >= hub_count {
            return None;
        }
        let before: usize = self.table_counts[..layer].iter().map(|&c| usize::from(c)).sum();
        let b = *self.tables.get((before + table) * hub_count + dest)?;
        (b != 0).then_some(Branch { slot: b & 7, weight: b >> 3 })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Connection {
    pub name: String,
    pub start: u8,
    pub end: u8,
    /// `CLASS_*` bits.
    pub classes: u32,
    /// `ATTR_*` bits.
    pub attributes: u32,
}

impl Connection {
    pub fn allows(&self, class: u32) -> bool {
        self.classes & class != 0
    }

    pub fn one_way(&self) -> bool {
        self.attributes & ATTR_ONE_WAY != 0
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Plan {
    /// Hash of the `lvl_` sub-level the `plan` sits in (`None` at top level).
    pub sublevel: Option<u32>,
    pub hubs: Vec<Hub>,
    pub connections: Vec<Connection>,
}

impl Plan {
    /// Hub index by name (case-insensitive).
    pub fn hub(&self, name: &str) -> Option<usize> {
        self.hubs.iter().position(|h| h.name.eq_ignore_ascii_case(name))
    }

    /// Neighbours of hub `i` reachable by `class`, respecting one-way
    /// connections (which run start to end): `(hub, connection)` pairs.
    pub fn neighbours(&self, i: usize, class: u32) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.connections.iter().enumerate().filter_map(move |(k, c)| {
            if !c.allows(class) {
                return None;
            }
            if usize::from(c.start) == i {
                Some((usize::from(c.end), k))
            } else if usize::from(c.end) == i && !c.one_way() {
                Some((usize::from(c.start), k))
            } else {
                None
            }
        })
    }
}

fn name16(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    let b = &b[..end];
    std::str::from_utf8(b).map_or_else(|_| b.iter().map(|&c| char::from(c)).collect(), str::to_owned)
}

/// Decode a `plan` chunk. Indices are checked: every connection names two
/// existing hubs and every hub slot an existing connection.
pub fn parse_plan(c: Chunk<'_>, sublevel: Option<u32>) -> Result<Plan> {
    if c.id != b"plan" {
        return Err(Error::WrongChunk { expected: "plan", got: c.id.to_string() });
    }
    let missing = |what| Error::Missing { what, offset: c.offset };
    let info = c.child(b"INFO").ok_or(missing("plan INFO"))?;
    let node = c.child(b"NODE").ok_or(missing("plan NODE"))?;
    let arcs = c.child(b"ARCS").ok_or(missing("plan ARCS"))?;
    let mut r = info.reader();
    let (nh, nc, layers) = (usize::from(r.u16()?), usize::from(r.u16()?), usize::from(r.u16()?));
    let invalid = |offset, what: String| Error::Invalid { offset, what };
    if layers != LAYERS {
        return Err(invalid(info.offset, format!("plan has {layers} layers, expected {LAYERS}")));
    }
    if arcs.data.len() != nc * 26 {
        return Err(invalid(arcs.offset, format!("ARCS is {} bytes for {nc} connections", arcs.data.len())));
    }
    let connections: Vec<Connection> = arcs
        .data
        .as_chunks::<26>()
        .0
        .iter()
        .map(|a| Connection {
            name: name16(&a[..16]),
            start: a[16],
            end: a[17],
            classes: u32::from_le_bytes(a[18..22].try_into().unwrap()),
            attributes: u32::from_le_bytes(a[22..26].try_into().unwrap()),
        })
        .collect();
    if let Some((i, a)) =
        connections.iter().enumerate().find(|(_, a)| usize::from(a.start) >= nh || usize::from(a.end) >= nh)
    {
        return Err(invalid(arcs.offset, format!("connection {i} joins hubs {}-{} of {nh}", a.start, a.end)));
    }
    // Each hub is at least 45 bytes, which bounds the allocation.
    if nh * 45 > node.data.len() {
        return Err(invalid(node.offset, format!("NODE is {} bytes, too small for {nh} hubs", node.data.len())));
    }
    let mut hubs = Vec::with_capacity(nh);
    let mut r = node.reader();
    for i in 0..nh {
        let name = name16(r.bytes(16)?);
        let position = [r.f32()?, r.f32()?, r.f32()?];
        let radius = r.f32()?;
        let slots = r.bytes(8)?;
        let table_counts: [u8; LAYERS] = r.bytes(LAYERS)?.try_into().unwrap();
        let used = slots.iter().take_while(|&&s| s != 0xff).count();
        if slots[used..].iter().any(|&s| s != 0xff) {
            return Err(invalid(node.offset, format!("hub {i} ({name}) has a gap in its connection slots")));
        }
        let connections_of: Vec<u8> = slots[..used].to_vec();
        if let Some(&s) = connections_of.iter().find(|&&s| usize::from(s) >= nc) {
            return Err(invalid(node.offset, format!("hub {i} ({name}) names connection {s} of {nc}")));
        }
        let ntables: usize = table_counts.iter().map(|&n| usize::from(n)).sum();
        let tables = r.bytes(ntables * nh)?.to_vec();
        hubs.push(Hub { name, position, radius, connections: connections_of, table_counts, tables });
    }
    if !r.remaining().is_empty() {
        return Err(invalid(node.offset, format!("{} bytes left after {nh} hubs", r.remaining().len())));
    }
    Ok(Plan { sublevel, hubs, connections })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut v = id.to_vec();
        v.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        v.extend_from_slice(payload);
        while !v.len().is_multiple_of(4) {
            v.push(0);
        }
        v
    }

    fn hub(name: &str, x: f32, slots: &[u8], counts: [u8; 5], tables: &[u8]) -> Vec<u8> {
        let mut v = name.as_bytes().to_vec();
        v.resize(16, 0);
        for f in [x, 0.0, 0.0, 2.0] {
            v.extend_from_slice(&f.to_le_bytes());
        }
        let mut s = slots.to_vec();
        s.resize(8, 0xff);
        v.extend(s);
        v.extend(counts);
        v.extend_from_slice(tables);
        v
    }

    fn plan(nodes: &[u8], arcs: &[u8], nh: u16, nc: u16) -> Vec<u8> {
        let mut info = nh.to_le_bytes().to_vec();
        info.extend(nc.to_le_bytes());
        info.extend(5u16.to_le_bytes());
        let mut body = chunk(b"INFO", &info);
        body.extend(chunk(b"NODE", nodes));
        body.extend(chunk(b"ARCS", arcs));
        chunk(b"plan", &body)
    }

    fn arc(name: &str, s: u8, e: u8, classes: u32, attrs: u32) -> Vec<u8> {
        let mut v = name.as_bytes().to_vec();
        v.resize(16, 0);
        v.extend([s, e]);
        v.extend(classes.to_le_bytes());
        v.extend(attrs.to_le_bytes());
        v
    }

    #[test]
    fn two_hubs_one_connection() {
        let mut nodes = hub("Hub0", 1.0, &[0], [1, 0, 0, 0, 0], &[0, 0xf8]);
        nodes.extend(hub("Hub1", 5.0, &[0], [1, 0, 0, 0, 0], &[0xf8, 0]));
        let file = plan(&nodes, &arc("c", 0, 1, CLASS_SOLDIER, ATTR_ONE_WAY), 2, 1);
        let c = ucfb::ChunkIter::new(&file, 0).next().unwrap().unwrap();
        let p = parse_plan(c, None).unwrap();
        assert_eq!(p.hubs.len(), 2);
        // Stored as is: the plan is in the engine's space.
        assert_eq!(p.hubs[0].position, [1.0, 0.0, 0.0]);
        assert_eq!(p.hubs[0].branch(2, 0, 0, 1), Some(Branch { slot: 0, weight: 31 }));
        assert_eq!(p.hubs[0].branch(2, 0, 0, 0), None);
        assert_eq!(p.neighbours(0, CLASS_SOLDIER).collect::<Vec<_>>(), vec![(1, 0)]);
        assert_eq!(p.neighbours(1, CLASS_SOLDIER).count(), 0, "one-way");
        assert_eq!(p.neighbours(0, CLASS_HOVER).count(), 0);
    }

    #[test]
    fn bad_indices_are_errors() {
        let nodes = hub("Hub0", 1.0, &[3], [0; 5], &[]);
        let file = plan(&nodes, &arc("c", 0, 0, 1, 0), 1, 1);
        let c = ucfb::ChunkIter::new(&file, 0).next().unwrap().unwrap();
        assert!(parse_plan(c, None).is_err());
        let nodes = hub("Hub0", 1.0, &[0], [0; 5], &[]);
        let file = plan(&nodes, &arc("c", 0, 9, 1, 0), 1, 1);
        let c = ucfb::ChunkIter::new(&file, 0).next().unwrap().unwrap();
        assert!(parse_plan(c, None).is_err());
    }

    #[test]
    fn huge_hub_count_does_not_allocate() {
        let file = plan(&[], &[], u16::MAX, 0);
        let c = ucfb::ChunkIter::new(&file, 0).next().unwrap().unwrap();
        assert!(parse_plan(c, None).is_err());
    }
}
