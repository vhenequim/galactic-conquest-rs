//! `entc`, `wpnc`, `ordc` and `expc`: game object classes (the munged form
//! of the modding tools' `.odf` files) for entities, weapons, ordnance and
//! explosions.
//!
//! Layout, as found in the retail PC data:
//!
//! ```text
//! entc | wpnc | ordc | expc
//!   BASE  cstr parent: another class's name, or for a root class the
//!         engine class label (soldier, cannon, bolt, explosion, ...)
//!   TYPE  cstr the class's own name
//!   PROP  x n, in file order: u32 FNV-1a hash of the property name
//!         ([`ucfb::fnv1a`]), then the value as a cstr
//! ```
//!
//! Property names are stored only as hashes; [`names`] maps them back for
//! the names we know. Keys repeat: list properties (`WeaponName`,
//! `DropItemClass`, `ControlSpeed`) and sections (`WeaponSection` /
//! `CameraSection` followed by the keys that belong to them) rely on the
//! order. Values are text exactly as the `.odf` had them (`"0.80"`, `".25"`,
//! `"0.0 1.8 0.0"`, `"com_weap_inf_ammo_empty"`, `"turret_whir_lp defer"`).
//!
//! A class only carries the properties it sets itself. [`db::OdfDb`] loads
//! many files, follows `BASE` chains (across files: side classes inherit
//! from `com_*` classes in `ingame.lvl`) and gives a merged view;
//! [`views`] reads that view into typed soldier, weapon, ordnance and
//! explosion classes. Each `lvl_` sub-level is self-contained, so the same
//! class appears in many sub-levels and files; [`db::OdfDb`] keeps the
//! first copy.

pub mod db;
pub mod names;
pub mod views;

pub use db::{LoadReport, OdfDb, Resolved};
pub use views::{ExplosionClass, OrdnanceClass, SoldierClass, WeaponClass};

use ucfb::Chunk;

/// Errors from class decoding and lookup. Bad data never panics.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Ucfb(#[from] ucfb::Error),
    #[error("expected an entc, wpnc, ordc or expc chunk, got {0}")]
    WrongChunk(String),
    #[error("{0} chunk at offset {1:#x} has no TYPE (class name)")]
    MissingType(&'static str, usize),
    #[error("PROP at offset {0:#x} is {1} bytes, shorter than its 4-byte hash")]
    ShortProp(usize, usize),
    #[error("unexpected {id} field in class {class}")]
    UnexpectedField { class: String, id: String },
    #[error("no class named {0}")]
    NoClass(String),
    #[error("class {class} inherits in a loop (through {through})")]
    Cycle { class: String, through: String },
    #[error("class {0} has a base chain deeper than {max} classes", max = db::MAX_CHAIN)]
    TooDeep(String),
    #[error("class {class} is a {kind} class, not a {wanted}")]
    WrongKind { class: String, kind: OdfKind, wanted: &'static str },
}

pub type Result<T> = std::result::Result<T, Error>;

/// Which chunk a class came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum OdfKind {
    /// `entc`: soldiers, vehicles, buildings, props, command posts, ...
    Entity,
    /// `wpnc`
    Weapon,
    /// `ordc`
    Ordnance,
    /// `expc`
    Explosion,
}

impl OdfKind {
    /// The kind stored in a chunk with this id.
    pub fn from_id(id: &[u8; 4]) -> Option<Self> {
        match id {
            b"entc" => Some(Self::Entity),
            b"wpnc" => Some(Self::Weapon),
            b"ordc" => Some(Self::Ordnance),
            b"expc" => Some(Self::Explosion),
            _ => None,
        }
    }

    pub fn chunk_id(self) -> &'static str {
        match self {
            Self::Entity => "entc",
            Self::Weapon => "wpnc",
            Self::Ordnance => "ordc",
            Self::Explosion => "expc",
        }
    }

    pub const ALL: [OdfKind; 4] = [Self::Entity, Self::Weapon, Self::Ordnance, Self::Explosion];
}

impl std::fmt::Display for OdfKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Entity => "entity",
            Self::Weapon => "weapon",
            Self::Ordnance => "ordnance",
            Self::Explosion => "explosion",
        })
    }
}

/// One `PROP`: the name hash, the name when [`names`] knows it, and the value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prop {
    pub hash: u32,
    pub name: Option<&'static str>,
    pub value: String,
}

/// One decoded class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OdfClass {
    /// `TYPE`.
    pub name: String,
    pub kind: OdfKind,
    /// `BASE`: the parent class, or the engine class label for a root.
    pub base: String,
    /// Every `PROP` in file order.
    pub props: Vec<Prop>,
}

impl OdfClass {
    /// Decode an `entc`/`wpnc`/`ordc`/`expc` chunk.
    pub fn parse(c: Chunk<'_>) -> Result<Self> {
        let kind = OdfKind::from_id(&c.id.0).ok_or_else(|| Error::WrongChunk(c.id.to_string()))?;
        let mut name = None;
        let mut base = String::new();
        let mut props = Vec::new();
        let mut unexpected = None;
        for field in c.children() {
            let field = field?;
            match &field.id.0 {
                b"TYPE" => name = Some(field.as_cstr_lossy().into_owned()),
                b"BASE" => base = field.as_cstr_lossy().into_owned(),
                b"PROP" => {
                    if field.data.len() < 4 {
                        return Err(Error::ShortProp(field.offset, field.data.len()));
                    }
                    let hash = u32::from_le_bytes(field.data[..4].try_into().unwrap());
                    let value = Chunk { id: field.id, data: &field.data[4..], offset: field.offset + 4 };
                    props.push(Prop { hash, name: names::name_of(hash), value: value.as_cstr_lossy().into_owned() });
                }
                _ => unexpected = unexpected.or(Some(field.id.to_string())),
            }
        }
        let name = name.ok_or(Error::MissingType(kind.chunk_id(), c.offset))?;
        if let Some(id) = unexpected {
            return Err(Error::UnexpectedField { class: name, id });
        }
        Ok(Self { name, kind, base, props })
    }

    /// The last value this class gives the property, looked up by name
    /// (case-insensitive, like the engine's hash).
    pub fn get(&self, key: &str) -> Option<&str> {
        self.get_hash(ucfb::fnv1a(key))
    }

    pub fn get_hash(&self, hash: u32) -> Option<&str> {
        self.props.iter().rev().find(|p| p.hash == hash).map(|p| p.value.as_str())
    }

    /// Every value this class gives the property, in order.
    pub fn all<'s>(&'s self, key: &str) -> impl Iterator<Item = &'s str> + 's {
        let hash = ucfb::fnv1a(key);
        self.props.iter().filter(move |p| p.hash == hash).map(|p| p.value.as_str())
    }

    /// True when this class sets the property at least once.
    pub fn has_hash(&self, hash: u32) -> bool {
        self.props.iter().any(|p| p.hash == hash)
    }
}

/// Every class chunk in a file, with the hash of the sub-level it sits in,
/// plus the problems met (walk errors and classes that failed to decode).
/// Classes before a problem are still returned.
pub fn classes_in(root: Chunk<'_>) -> (Vec<(OdfClass, Option<u32>)>, Vec<String>) {
    let mut out = Vec::new();
    let mut problems = Vec::new();
    let walk = crate::for_each_asset(root, &mut |c, level| {
        if OdfKind::from_id(&c.id.0).is_some() {
            match OdfClass::parse(c) {
                Ok(class) => out.push((class, level)),
                Err(e) => problems.push(format!("{} at {:#x}: {e}", c.id, c.offset)),
            }
        }
    });
    problems.extend(walk.into_iter().map(|e| e.to_string()));
    (out, problems)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn chunk(id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut v = id.to_vec();
        v.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        v.extend_from_slice(payload);
        while !v.len().is_multiple_of(4) {
            v.push(0);
        }
        v
    }

    pub fn cstr(s: &str) -> Vec<u8> {
        let mut v = s.as_bytes().to_vec();
        v.push(0);
        v
    }

    pub fn prop(key: &str, value: &str) -> Vec<u8> {
        let mut p = ucfb::fnv1a(key).to_le_bytes().to_vec();
        p.extend(cstr(value));
        chunk(b"PROP", &p)
    }

    /// A class chunk with the given props.
    pub fn class(id: &[u8; 4], name: &str, base: &str, props: &[(&str, &str)]) -> Vec<u8> {
        let mut body = chunk(b"BASE", &cstr(base));
        body.extend(chunk(b"TYPE", &cstr(name)));
        for (k, v) in props {
            body.extend(prop(k, v));
        }
        chunk(id, &body)
    }

    pub fn file(classes: &[Vec<u8>]) -> Vec<u8> {
        chunk(b"ucfb", &classes.concat())
    }

    #[test]
    fn parses_class_with_repeats() {
        let bytes = file(&[class(
            b"wpnc",
            "imp_weap_inf_rifle",
            "com_weap_inf_rifle",
            &[("ShotDelay", "0.2"), ("FlashColor", "255 80 80 255"), ("ShotDelay", "0.166")],
        )]);
        let root = Chunk::root(&bytes).unwrap();
        let (classes, problems) = classes_in(root);
        assert!(problems.is_empty(), "{problems:?}");
        let (c, level) = &classes[0];
        assert_eq!(*level, None);
        assert_eq!(c.kind, OdfKind::Weapon);
        assert_eq!(c.name, "imp_weap_inf_rifle");
        assert_eq!(c.base, "com_weap_inf_rifle");
        assert_eq!(c.props.len(), 3);
        assert_eq!(c.props[0].name, Some("ShotDelay"));
        assert_eq!(c.get("shotdelay"), Some("0.166"));
        assert_eq!(c.all("ShotDelay").collect::<Vec<_>>(), ["0.2", "0.166"]);
    }

    #[test]
    fn bad_classes_are_errors() {
        let short = chunk(b"entc", &[chunk(b"TYPE", &cstr("x")), chunk(b"PROP", &[1, 2])].concat());
        let untyped = chunk(b"entc", &chunk(b"BASE", &cstr("soldier")));
        let odd = chunk(b"ordc", &[chunk(b"TYPE", &cstr("y")), chunk(b"XTRA", &[0; 4])].concat());
        let bytes = file(&[short, untyped, odd]);
        let (classes, problems) = classes_in(Chunk::root(&bytes).unwrap());
        assert!(classes.is_empty());
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert!(problems[0].contains("shorter than its 4-byte hash"));
        assert!(problems[1].contains("no TYPE"));
        assert!(problems[2].contains("unexpected XTRA"));
    }

    #[test]
    fn value_without_nul_and_non_utf8() {
        let mut p = ucfb::fnv1a("GeometryName").to_le_bytes().to_vec();
        p.extend_from_slice(b"caf\xe9");
        let body = [chunk(b"TYPE", &cstr("z")), chunk(b"PROP", &p)].concat();
        let bytes = file(&[chunk(b"entc", &body)]);
        let (classes, _) = classes_in(Chunk::root(&bytes).unwrap());
        assert_eq!(classes[0].0.get("GeometryName"), Some("caf\u{e9}"));
        assert_eq!(classes[0].0.base, "");
    }
}
