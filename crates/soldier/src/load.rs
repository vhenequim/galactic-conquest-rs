//! Loading a soldier class from the install.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use swbf_assets::anim::{self, AnimBank, AnimSkeleton, NameTable};
use swbf_assets::model;
use swbf_assets::odf::{OdfDb, SoldierClass};
use swbf_assets::texture;
use ucfb::Chunk;

use crate::animator::ThirdPersonRig;
use crate::clips::ClipLibrary;
use crate::hitbox::{HitboxRig, ZoneMultipliers};
use crate::math::Xform;
use crate::mesh::{build_rigid, build_skinned};
use crate::skeleton::Skeleton;
use crate::viewmodel::FirstPersonRig;
use crate::{Error, FirstPersonAsset, Hardpoint, Result, SoldierAsset, WeaponModel};

/// The bytes of the level files a soldier is read from.
#[derive(Debug, Clone, Default)]
pub struct SourceFiles {
    /// `ingame.lvl`: the `human_*` animation banks and skeletons, the `com_*` base classes.
    pub ingame: Vec<u8>,
    /// The side file (`side/imp.lvl`): the class, its model and weapons.
    pub side: Vec<u8>,
    /// The first-person file named by the class's `FirstPerson`
    /// (`fpm/imp/impstrp.lvl`), when there is one.
    pub first_person: Option<Vec<u8>>,
}

/// The side file of a class: `side/<prefix>.lvl` for a class named
/// `<prefix>_...` (`imp_inf_rifleman` -> `side/imp.lvl`).
pub fn side_file(lvl_dir: &Path, class: &str) -> PathBuf {
    let prefix = class.split('_').next().unwrap_or(class).to_ascii_lowercase();
    lvl_dir.join("side").join(format!("{prefix}.lvl"))
}

/// The first-person file of a class: `FirstPerson` `IMP\impstrp;model`
/// is `fpm/imp/impstrp.lvl`.
pub fn first_person_file(lvl_dir: &Path, class: &SoldierClass) -> Option<PathBuf> {
    let fp = class.first_person.as_deref()?;
    let folder = fp.split(';').next().filter(|f| !f.is_empty() && fp.contains(';'))?;
    let mut p = lvl_dir.join("fpm");
    for part in folder.split(['\\', '/']).filter(|s| !s.is_empty()) {
        p.push(part.to_ascii_lowercase());
    }
    p.set_extension("lvl");
    Some(p)
}

fn read(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|source| Error::Io { path: path.to_owned(), source })
}

/// Load a soldier class (`imp_inf_rifleman`) from an install's `_lvl_pc`
/// folder: `ingame.lvl`, the side file and the first-person file.
pub fn load_soldier(lvl_dir: &Path, class: &str) -> Result<SoldierAsset> {
    let ingame = read(&lvl_dir.join("ingame.lvl"))?;
    let side = read(&side_file(lvl_dir, class))?;
    let db = odf_db(&ingame, &side)?;
    let sc = db.soldier(class).map_err(|e| Error::Class(class.to_owned(), e.to_string()))?;
    let first_person = first_person_file(lvl_dir, &sc).filter(|p| p.is_file()).map(|p| read(&p)).transpose()?;
    load_soldier_from(&SourceFiles { ingame, side, first_person }, class)
}

/// Load from the install found by `swbf_assets::install::find`.
pub fn load_soldier_from_install(class: &str) -> Result<SoldierAsset> {
    let root = swbf_assets::install::find().ok_or(Error::NoInstall)?;
    load_soldier(&swbf_assets::install::lvl_dir(&root), class)
}

fn odf_db(ingame: &[u8], side: &[u8]) -> Result<OdfDb> {
    let mut db = OdfDb::new();
    for (name, bytes) in [("ingame.lvl", ingame), ("side", side)] {
        db.load(name, bytes).map_err(|e| Error::Format(format!("{name}: {e}")))?;
    }
    Ok(db)
}

/// The models, skeletons, LOD groups, textures and animation chunks of one file.
#[derive(Default)]
struct Index<'a> {
    modls: BTreeMap<String, Chunk<'a>>,
    skels: BTreeMap<String, Chunk<'a>>,
    lods: BTreeMap<String, String>,
    texs: BTreeMap<String, Chunk<'a>>,
    zaas: Vec<Chunk<'a>>,
    zafs: Vec<Chunk<'a>>,
}

fn index(bytes: &[u8]) -> Result<Index<'_>> {
    let root = Chunk::root(bytes).map_err(|e| Error::Format(e.to_string()))?;
    let mut ix = Index::default();
    swbf_assets::for_each_asset(root, &mut |c, _| {
        let name = || swbf_assets::asset_name(c).map(|n| n.to_ascii_lowercase());
        match &c.id.0 {
            b"modl" => {
                if let Some(n) = name() {
                    ix.modls.entry(n).or_insert(c);
                }
            }
            b"skel" => {
                if let Some(i) = c.child(b"INFO") {
                    ix.skels.entry(i.as_cstr_lossy().to_ascii_lowercase()).or_insert(c);
                }
            }
            b"gmod" => {
                if let Ok(g) = model::parse_lod_group(c)
                    && let Some(l) = g.lods.iter().min_by_key(|l| l.level)
                {
                    ix.lods.entry(g.name.to_ascii_lowercase()).or_insert_with(|| l.model.to_ascii_lowercase());
                }
            }
            b"tex_" => {
                if let Some(n) = swbf_assets::asset_name(c) {
                    ix.texs.entry(texture::file_stem(&n)).or_insert(c);
                }
            }
            b"zaa_" => ix.zaas.push(c),
            b"zaf_" => ix.zafs.push(c),
            _ => {}
        }
    });
    Ok(ix)
}

/// A model and its `skel`, from the first index that has it (a `gmod`
/// name resolves to its LOD 0).
fn find_model<'a>(name: &str, files: &[&Index<'a>]) -> Option<(Chunk<'a>, Option<Chunk<'a>>)> {
    let key = name.to_ascii_lowercase();
    for ix in files {
        let k = if ix.modls.contains_key(&key) { key.clone() } else { ix.lods.get(&key).cloned().unwrap_or_default() };
        if let Some(m) = ix.modls.get(&k) {
            return Some((*m, ix.skels.get(&k).copied()));
        }
    }
    None
}

fn bank(ix: &Index<'_>, name: &str, table: &NameTable) -> Result<Option<AnimBank>> {
    for c in &ix.zaas {
        if swbf_assets::asset_name(*c).is_some_and(|n| n.eq_ignore_ascii_case(name)) {
            let mut b = anim::parse_bank(*c).map_err(|e| Error::Format(format!("zaa_ {name}: {e}")))?;
            b.resolve_names(table);
            return Ok(Some(b));
        }
    }
    Ok(None)
}

fn zaf(ix: &Index<'_>, name: &str) -> Result<Option<AnimSkeleton>> {
    for c in &ix.zafs {
        if swbf_assets::asset_name(*c).is_some_and(|n| n.eq_ignore_ascii_case(name)) {
            return anim::parse_skeleton(*c).map(Some).map_err(|e| Error::Format(format!("zaf_ {name}: {e}")));
        }
    }
    Ok(None)
}

/// Load a soldier class from the bytes of its files.
pub fn load_soldier_from(files: &SourceFiles, class: &str) -> Result<SoldierAsset> {
    let db = odf_db(&files.ingame, &files.side)?;
    let sc = db.soldier(class).map_err(|e| Error::Class(class.to_owned(), e.to_string()))?;
    let ingame = index(&files.ingame)?;
    let side = index(&files.side)?;
    let fp_ix = files.first_person.as_deref().map(index).transpose()?;
    let mut warnings = Vec::new();
    let mut wanted_textures: BTreeMap<String, String> = BTreeMap::new();
    let mut note_textures = |m: &model::Model| {
        for s in &m.segments {
            for t in s.material.textures.iter().filter(|t| !t.is_empty()) {
                wanted_textures.entry(texture::file_stem(t)).or_insert_with(|| t.clone());
            }
        }
    };

    // Animation data.
    let table = NameTable::standard(&["human", "humanfp"]);
    let human0_zaf = zaf(&ingame, "human_0")?.ok_or(Error::Missing("zaf_ human_0 in ingame.lvl".into()))?;
    let banks: Vec<AnimBank> = ["human_0", "human_1"]
        .iter()
        .map(|b| bank(&ingame, b, &table))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect();
    if banks.is_empty() {
        return Err(Error::Missing("zaa_ human_0 in ingame.lvl".into()));
    }

    // Third-person model and skeleton.
    let geometry = sc.geometry_name.clone().ok_or_else(|| Error::Missing(format!("GeometryName of {class}")))?;
    let (modl_chunk, skel_chunk) =
        find_model(&geometry, &[&side, &ingame]).ok_or_else(|| Error::Missing(format!("model {geometry}")))?;
    let tp_model = model::parse_model(modl_chunk).map_err(|e| Error::Format(format!("model {geometry}: {e}")))?;
    let tp_skel = skel_chunk
        .map(model::parse_skeleton)
        .transpose()
        .map_err(|e| Error::Format(format!("skel of {geometry}: {e}")))?;
    note_textures(&tp_model);
    let skeleton = Skeleton::from_sources(&human0_zaf, tp_skel.as_ref());
    let bank_refs: Vec<&AnimBank> = banks.iter().collect();
    let library = ClipLibrary::from_banks(&bank_refs, &skeleton);
    let rig = ThirdPersonRig::new(skeleton, library);
    let missing = rig.clips.missing();
    if !missing.is_empty() {
        warnings.push(format!("third-person clip roles missing: {}", missing.join(", ")));
    }

    // Weapon (the first primary-channel slot).
    let primary = sc.weapons.iter().find(|w| w.channel == 0).map(|w| w.name.clone());
    let weapon_class =
        primary.as_deref().and_then(|w| db.weapon(w).map_err(|e| warnings.push(format!("weapon {w}: {e}"))).ok());
    let mut weapon_raw = None;
    let mut weapon_fp_raw = None;
    if let Some(w) = &weapon_class {
        for (geom, slot) in [(&w.geometry_name, &mut weapon_raw), (&w.high_res_geometry, &mut weapon_fp_raw)] {
            let Some(g) = geom else { continue };
            let mut sources: Vec<&Index<'_>> = vec![&side, &ingame];
            if let Some(f) = &fp_ix {
                sources.insert(0, f);
            }
            match find_model(g, &sources) {
                Some((m, s)) => match model::parse_model(m) {
                    Ok(pm) => {
                        note_textures(&pm);
                        let sk = s.and_then(|s| model::parse_skeleton(s).ok());
                        *slot = Some((pm, sk));
                    }
                    Err(e) => warnings.push(format!("weapon model {g}: {e}")),
                },
                None => warnings.push(format!("weapon model {g} not found")),
            }
        }
    }

    // First person.
    let fp_model_name = sc.first_person_model().map(str::to_owned);
    let mut fp_raw = None;
    if let Some(name) = &fp_model_name {
        let mut sources: Vec<&Index<'_>> = vec![&side];
        if let Some(f) = &fp_ix {
            sources.insert(0, f);
        }
        match find_model(name, &sources) {
            Some((m, s)) => match model::parse_model(m) {
                Ok(pm) => {
                    note_textures(&pm);
                    fp_raw = Some((pm, m, s.and_then(|s| model::parse_skeleton(s).ok())));
                }
                Err(e) => warnings.push(format!("first-person model {name}: {e}")),
            },
            None => warnings.push(format!("first-person model {name} not found (FirstPerson file missing?)")),
        }
    }

    // Textures, best stored format, mip 0.
    let override_texture = db.resolve(class).ok().and_then(|r| r.get("OverrideTexture")).map(texture::file_stem);
    if let Some(o) = &override_texture {
        wanted_textures.entry(o.clone()).or_insert_with(|| o.clone());
    }
    let mut textures = BTreeMap::new();
    for (stem, name) in &wanted_textures {
        let chunk = fp_ix.iter().chain([&side, &ingame]).find_map(|ix| ix.texs.get(stem).copied());
        let Some(c) = chunk else {
            warnings.push(format!("texture {name} not found"));
            continue;
        };
        let image = texture::Texture::parse(c).map_err(|e| e.to_string()).and_then(|t| {
            let best = t.best().ok_or_else(|| "no stored format".to_owned())?;
            texture::decode(best, 0, 0).map_err(|e| e.to_string())
        });
        match image {
            Ok(i) => {
                textures.insert(stem.clone(), gc_scene::Texture { width: i.width, height: i.height, rgba: i.rgba });
            }
            Err(e) => warnings.push(format!("texture {name}: {e}")),
        }
    }
    let mut lookup = |t: &str| Some(texture::file_stem(t)).filter(|s| textures.contains_key(s));

    let mut tp = build_skinned(&tp_model, Some(modl_chunk), tp_skel.as_ref(), &rig.skeleton, &mut lookup);
    if let Some(o) = override_texture.filter(|o| textures.contains_key(o)) {
        for p in &mut tp.parts {
            if p.mesh.material.texture.is_some() {
                p.mesh.material.texture = Some(o.clone());
            }
        }
    }
    let hitboxes = HitboxRig::fit(&rig.skeleton, &tp, &ZoneMultipliers::default());

    let weapon_model = |raw: &Option<(model::Model, Option<model::Skeleton>)>,
                        skeleton: &Skeleton,
                        lookup: &mut dyn FnMut(&str) -> Option<String>| {
        let (m, s) = raw.as_ref()?;
        let w = weapon_class.as_ref()?;
        let mut lk = |t: &str| lookup(t);
        let model = build_rigid(m, s.as_ref(), &mut lk);
        let hardpoints: Vec<Hardpoint> = s
            .as_ref()
            .map(|s| {
                let world = s.world_transforms();
                s.nodes
                    .iter()
                    .zip(world)
                    .filter(|(n, _)| n.name.to_ascii_lowercase().starts_with("hp_"))
                    .map(|(n, t)| Hardpoint { name: n.name.clone(), transform: crate::space::xform_from_game(&t) })
                    .collect()
            })
            .unwrap_or_default();
        let fire = w.fire_point_name.as_deref().unwrap_or("hp_fire");
        Some(WeaponModel {
            class: w.name.clone(),
            fire_point: hardpoints.iter().position(|h| h.name.eq_ignore_ascii_case(fire)),
            hardpoints,
            model,
            attach_joint: skeleton.find("hp_weapons"),
        })
    };
    let weapon = weapon_model(&weapon_raw, &rig.skeleton, &mut lookup);

    let first_person = match (fp_raw, zaf(&ingame, "humanfp")?, bank(&ingame, "humanfp", &table)?) {
        (Some((m, chunk, s)), Some(fz), Some(fb)) => {
            let skeleton = Skeleton::from_sources(&fz, s.as_ref());
            let library = ClipLibrary::from_banks(&[&fb], &skeleton);
            let model = build_skinned(&m, Some(chunk), s.as_ref(), &skeleton, &mut lookup);
            let fp_rig = FirstPersonRig::new(skeleton, library);
            let missing = fp_rig.clips.missing();
            if !missing.is_empty() {
                warnings.push(format!("first-person clip roles missing: {}", missing.join(", ")));
            }
            let weapon = weapon_model(&weapon_fp_raw, &fp_rig.skeleton, &mut lookup);
            Some(FirstPersonAsset { model, rig: fp_rig, weapon })
        }
        (Some(_), _, _) => {
            warnings.push("humanfp skeleton or bank missing from ingame.lvl".into());
            None
        }
        _ => None,
    };

    Ok(SoldierAsset {
        class: class.to_owned(),
        odf: sc,
        model: tp,
        rig,
        hitboxes,
        weapon,
        first_person,
        textures,
        warnings,
    })
}

impl WeaponModel {
    /// The fire point (muzzle) in the weapon's model space.
    pub fn muzzle(&self) -> Option<Xform> {
        self.fire_point.and_then(|i| self.hardpoints.get(i)).map(|h| h.transform)
    }

    /// The weapon's model-space placement for the animated skeleton's
    /// model-space transforms (it hangs from [`WeaponModel::attach_joint`]
    /// with no offset).
    pub fn placement(&self, model_pose: &[Xform]) -> Xform {
        self.attach_joint.and_then(|j| model_pose.get(j)).copied().unwrap_or_default()
    }
}
