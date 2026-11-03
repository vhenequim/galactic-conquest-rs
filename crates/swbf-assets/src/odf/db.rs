//! A set of classes loaded from many files, with `BASE` inheritance.
//!
//! The engine looks classes up by name, case-insensitively, and the first
//! definition loaded wins; [`OdfDb`] does the same. Later copies are counted
//! as duplicates, and copies that differ from the kept one are recorded as
//! [`Conflict`]s. Load files in the order the game does (`ingame.lvl`, then
//! the side files, then the map) to get the same winners.
//!
//! Inheritance: a class's `BASE` names its parent; the chain ends at a class
//! whose `BASE` is not a loaded class, normally an engine class label from
//! [`ENGINE_LABELS`]. The merged view ([`Resolved`]) answers each property
//! from the most derived class that sets it; when that class sets it more
//! than once, [`Resolved::get`] takes the last value and [`Resolved::all`]
//! returns all of them (list keys such as `WeaponName`).

use std::collections::HashMap;

use ucfb::Chunk;

use super::{Error, OdfClass, OdfKind, Result, classes_in};

/// Longest `BASE` chain followed. Retail chains are at most 5 deep; the
/// limit stops crafted files from making lookups slow.
pub const MAX_CHAIN: usize = 64;

/// The engine class labels the retail root classes name as their `BASE`
/// (`ClassLabel` in the `.odf`). A chain that ends at any other name is
/// missing a class: see [`Resolved::unresolved_base`].
pub const ENGINE_LABELS: &[&str] = &[
    // entc
    "animatedprop",
    "armedbuilding",
    "asteroid",
    "building",
    "cloth",
    "commandflyer",
    "commandpost",
    "commandwalker",
    "defensegridturret",
    "destructablebuilding",
    "door",
    "droid",
    "dusteffect",
    "flag",
    "flyer",
    "godray",
    "grasspatch",
    "hologram",
    "hover",
    "leafpatch",
    "light",
    "mine",
    "portableturret",
    "powerupitem",
    "powerupstation",
    "prop",
    "remoteterminal",
    "rumbleeffect",
    "soldier",
    "soundambiencestatic",
    "soundambiencestreaming",
    "trap",
    "vehiclespawn",
    "walker",
    "walkerdroid",
    // expc
    "explosion",
    // ordc
    "beam",
    "bolt",
    "bullet",
    "emitterordnance",
    "fatray",
    "meleethrowordnance",
    "missile",
    "shell",
    "sticky",
    "towcable",
    // wpnc
    "areaeffectweapon",
    "cannon",
    "destruct",
    "detonator",
    "dispenser",
    "grenade",
    "invisibility",
    "launcher",
    "melee",
    "meleethrow",
    "remote",
    "repair",
    "shield",
    "towcableweapon",
    "weapon",
];

/// Where a kept class came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// The file label passed to [`OdfDb::load`].
    pub file: String,
    /// Hash of the `lvl_` sub-level it sits in, if any.
    pub sublevel: Option<u32>,
}

/// A later copy of a class that differs from the kept one.
#[derive(Debug, Clone)]
pub struct Conflict {
    pub class: String,
    pub kept: Source,
    pub ignored: Source,
}

/// What one [`OdfDb::load`] did.
#[derive(Debug, Clone, Default)]
pub struct LoadReport {
    /// Class chunks decoded.
    pub classes: usize,
    /// Classes new to the database.
    pub added: usize,
    /// Copies of a class already loaded, identical to the kept one.
    pub duplicates: usize,
    /// Copies that differ from the kept one (also in [`OdfDb::conflicts`]).
    pub conflicts: usize,
    /// Walk errors and classes that failed to decode.
    pub problems: Vec<String>,
}

/// Classes from any number of files, looked up by name.
#[derive(Debug, Clone, Default)]
pub struct OdfDb {
    classes: Vec<(OdfClass, Source)>,
    /// Lowercase name -> index into `classes`.
    index: HashMap<String, usize>,
    conflicts: Vec<Conflict>,
}

impl OdfDb {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add every class in a munged file. `file` labels the classes' source.
    /// Fails only when the bytes are not a UCFB file; damaged classes are
    /// skipped and listed in the report.
    pub fn load(&mut self, file: &str, bytes: &[u8]) -> Result<LoadReport> {
        let root = Chunk::root(bytes)?;
        let (classes, problems) = classes_in(root);
        let mut report = LoadReport { classes: classes.len(), problems, ..Default::default() };
        for (class, sublevel) in classes {
            match self.insert(class, Source { file: file.to_owned(), sublevel }) {
                Insert::Added => report.added += 1,
                Insert::Duplicate => report.duplicates += 1,
                Insert::Conflict => report.conflicts += 1,
            }
        }
        Ok(report)
    }

    /// Add one class unless a class of that name is already loaded.
    pub fn insert(&mut self, class: OdfClass, source: Source) -> Insert {
        let key = class.name.to_ascii_lowercase();
        if let Some(&i) = self.index.get(&key) {
            let (kept, kept_source) = &self.classes[i];
            let same =
                kept.kind == class.kind && kept.base.eq_ignore_ascii_case(&class.base) && kept.props == class.props;
            if same {
                return Insert::Duplicate;
            }
            self.conflicts.push(Conflict { class: class.name, kept: kept_source.clone(), ignored: source });
            return Insert::Conflict;
        }
        self.index.insert(key, self.classes.len());
        self.classes.push((class, source));
        Insert::Added
    }

    pub fn len(&self) -> usize {
        self.classes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.classes.is_empty()
    }

    /// Every kept class, in load order.
    pub fn iter(&self) -> impl Iterator<Item = (&OdfClass, &Source)> {
        self.classes.iter().map(|(c, s)| (c, s))
    }

    /// The class with this name (case-insensitive).
    pub fn get(&self, name: &str) -> Option<&OdfClass> {
        self.lookup(name).map(|i| &self.classes[i].0)
    }

    /// Where the class with this name was loaded from.
    pub fn source(&self, name: &str) -> Option<&Source> {
        self.lookup(name).map(|i| &self.classes[i].1)
    }

    pub fn conflicts(&self) -> &[Conflict] {
        &self.conflicts
    }

    fn lookup(&self, name: &str) -> Option<usize> {
        self.index.get(&name.to_ascii_lowercase()).copied()
    }

    /// The class and its ancestors, most derived first.
    pub fn chain(&self, name: &str) -> Result<Vec<&OdfClass>> {
        let mut chain: Vec<&OdfClass> = vec![self.get(name).ok_or_else(|| Error::NoClass(name.to_owned()))?];
        loop {
            let last = chain[chain.len() - 1];
            let Some(parent) = self.get(&last.base) else { break };
            if chain.iter().any(|c| std::ptr::eq(*c, parent)) {
                return Err(Error::Cycle { class: name.to_owned(), through: parent.name.clone() });
            }
            if chain.len() >= MAX_CHAIN {
                return Err(Error::TooDeep(name.to_owned()));
            }
            chain.push(parent);
        }
        Ok(chain)
    }

    /// The merged view of a class.
    pub fn resolve(&self, name: &str) -> Result<Resolved<'_>> {
        Ok(Resolved { chain: self.chain(name)? })
    }

    /// True when `name` is `ancestor` or inherits from it.
    pub fn is_a(&self, name: &str, ancestor: &str) -> bool {
        self.chain(name).is_ok_and(|ch| ch.iter().any(|c| c.name.eq_ignore_ascii_case(ancestor)))
    }
}

/// Result of [`OdfDb::insert`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Insert {
    Added,
    /// Same name and same content as the kept class.
    Duplicate,
    /// Same name, different content; the kept class stays.
    Conflict,
}

/// A class with its ancestors: the merged property view.
#[derive(Debug, Clone)]
pub struct Resolved<'a> {
    /// Most derived first; never empty.
    pub chain: Vec<&'a OdfClass>,
}

/// One property value of the merged view.
#[derive(Debug, Clone)]
pub struct Merged<'a> {
    pub hash: u32,
    pub name: Option<&'static str>,
    pub value: &'a str,
    /// The class it comes from: the most derived class that sets the key.
    pub from: &'a str,
    /// How many ancestors also set the key (and are overridden).
    pub overridden: usize,
}

impl<'a> Resolved<'a> {
    /// The class itself.
    pub fn class(&self) -> &'a OdfClass {
        self.chain[0]
    }

    pub fn name(&self) -> &'a str {
        &self.chain[0].name
    }

    pub fn kind(&self) -> OdfKind {
        self.chain[0].kind
    }

    /// The root's `BASE`: the engine class label (`soldier`, `cannon`, ...)
    /// unless the chain is cut short by a class that is not loaded.
    pub fn label(&self) -> &'a str {
        &self.chain[self.chain.len() - 1].base
    }

    /// The root's `BASE` when it is not an engine label, which means a class
    /// is missing (load the file that defines it, often `ingame.lvl`).
    pub fn unresolved_base(&self) -> Option<&'a str> {
        let label = self.label();
        (!ENGINE_LABELS.iter().any(|l| l.eq_ignore_ascii_case(label))).then_some(label)
    }

    /// The most derived class that sets the property.
    pub fn defining(&self, hash: u32) -> Option<&'a OdfClass> {
        self.chain.iter().copied().find(|c| c.has_hash(hash))
    }

    /// The property's effective value: the last value the most derived
    /// class that sets it gives.
    pub fn get(&self, key: &str) -> Option<&'a str> {
        self.get_hash(ucfb::fnv1a(key))
    }

    pub fn get_hash(&self, hash: u32) -> Option<&'a str> {
        self.defining(hash).and_then(|c| c.get_hash(hash))
    }

    /// Every value the most derived class that sets the property gives it.
    pub fn all(&self, key: &str) -> Vec<&'a str> {
        let hash = ucfb::fnv1a(key);
        match self.defining(hash) {
            Some(c) => c.props.iter().filter(|p| p.hash == hash).map(|p| p.value.as_str()).collect(),
            None => Vec::new(),
        }
    }

    /// The merged view: every property value that is not overridden, class
    /// by class from the root down, each class's values in file order (so
    /// sections such as `CameraSection` stay together).
    pub fn merged(&self) -> Vec<Merged<'a>> {
        let mut out = Vec::new();
        for (depth, class) in self.chain.iter().enumerate().rev() {
            for p in &class.props {
                // Overridden when a more derived class also sets the key.
                if self.chain[..depth].iter().any(|c| c.has_hash(p.hash)) {
                    continue;
                }
                let overridden = self.chain[depth + 1..].iter().filter(|c| c.has_hash(p.hash)).count();
                let name = super::names::name_of(p.hash);
                out.push(Merged { hash: p.hash, name, value: &p.value, from: &class.name, overridden });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{class, file};
    use super::*;

    fn db(classes: &[Vec<u8>]) -> OdfDb {
        let mut db = OdfDb::new();
        let report = db.load("test.lvl", &file(classes)).unwrap();
        assert!(report.problems.is_empty(), "{:?}", report.problems);
        db
    }

    #[test]
    fn inheritance_overrides_and_lists() {
        let db = db(&[
            class(b"entc", "com_inf_default", "soldier", &[("MaxHealth", "400.0"), ("MaxSpeed", "7.0")]),
            class(
                b"entc",
                "imp_inf_default_rifleman",
                "com_inf_default",
                &[("WeaponName", "imp_weap_inf_rifle"), ("WeaponName", "imp_weap_inf_pistol"), ("MaxSpeed", "6.0")],
            ),
            class(b"entc", "IMP_inf_rifleman", "imp_inf_default_rifleman", &[("GeometryName", "imp_inf_trooper")]),
        ]);
        let r = db.resolve("imp_inf_rifleman").unwrap();
        assert_eq!(r.chain.len(), 3);
        assert_eq!(r.label(), "soldier");
        assert_eq!(r.unresolved_base(), None);
        assert_eq!(r.get("MaxHealth"), Some("400.0"));
        assert_eq!(r.get("MaxSpeed"), Some("6.0"));
        assert_eq!(r.all("WeaponName"), ["imp_weap_inf_rifle", "imp_weap_inf_pistol"]);
        let merged = r.merged();
        let names: Vec<_> = merged.iter().map(|m| (m.name.unwrap(), m.value)).collect();
        assert_eq!(
            names,
            [
                ("MaxHealth", "400.0"),
                ("WeaponName", "imp_weap_inf_rifle"),
                ("WeaponName", "imp_weap_inf_pistol"),
                ("MaxSpeed", "6.0"),
                ("GeometryName", "imp_inf_trooper")
            ]
        );
        assert_eq!((merged[3].from, merged[3].overridden), ("imp_inf_default_rifleman", 1));
        assert!(db.is_a("imp_inf_rifleman", "COM_INF_DEFAULT"));
    }

    #[test]
    fn missing_parent_cycles_and_duplicates() {
        let mut d = db(&[
            class(b"entc", "a", "b", &[]),
            class(b"entc", "b", "a", &[]),
            class(b"wpnc", "orphan", "com_weap_inf_rifle", &[]),
        ]);
        assert!(matches!(d.resolve("a"), Err(Error::Cycle { .. })));
        assert_eq!(d.resolve("orphan").unwrap().unresolved_base(), Some("com_weap_inf_rifle"));
        assert!(matches!(d.resolve("nope"), Err(Error::NoClass(_))));
        let again = d.load("two.lvl", &file(&[class(b"entc", "A", "b", &[]), class(b"entc", "b", "c", &[])])).unwrap();
        assert_eq!((again.added, again.duplicates, again.conflicts), (0, 1, 1));
        assert_eq!(d.conflicts()[0].ignored.file, "two.lvl");
        assert_eq!(d.get("b").unwrap().base, "a");
    }

    #[test]
    fn long_chains_stop() {
        let classes: Vec<_> =
            (0..MAX_CHAIN + 5).map(|i| class(b"entc", &format!("c{i}"), &format!("c{}", i + 1), &[])).collect();
        let d = db(&classes);
        assert!(matches!(d.resolve("c0"), Err(Error::TooDeep(_))));
    }
}
