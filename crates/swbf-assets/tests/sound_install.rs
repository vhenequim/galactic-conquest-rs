//! The sounds of Mos Eisley in both eras, read from the player's install.
//! Skipped (passes with a note) when no install is found.

use std::time::Instant;

use swbf_assets::sound::{SoundLibrary, hash};

fn open(sublevel: &str) -> Option<SoundLibrary> {
    let Some(root) = swbf_assets::install::find() else {
        eprintln!("no Battlefront II install found; skipping");
        return None;
    };
    let t = Instant::now();
    let lib = SoundLibrary::open_world(&swbf_assets::install::lvl_dir(&root), "tat", sublevel).expect("sounds open");
    eprintln!("{sublevel}: {} properties indexed in {:.0} ms", lib.len(), t.elapsed().as_secs_f64() * 1000.0);
    Some(lib)
}

#[test]
fn galactic_civil_war_rifles_voice_and_ambience() {
    let Some(lib) = open("tat2gcw") else { return };
    let t = Instant::now();
    let (p, e11) = lib.decode_all("imp_weap_inf_rifle_fire").expect("E-11 fire");
    assert_eq!(p.samples, [(0x2eb9_5650, 1.0)]);
    assert_eq!(e11.len(), 1);
    assert_eq!((e11[0].rate, e11[0].channels), (44100, 1));
    assert!((e11[0].seconds() - 1.10).abs() < 0.05, "{}", e11[0].seconds());
    assert!(e11[0].peak() > 0.1);
    let params = lib.params(p);
    // The weapon template in core.lvl.
    assert_eq!((params.gain, params.min_distance, params.max_distance, params.roll_off), (0.7, 5.0, 400.0, 3.5));
    assert!(params.mode_3d);
    let (_, a280) = lib.decode_all("all_weap_inf_rifle_fire").expect("A280 fire");
    assert_ne!(a280[0].samples, e11[0].samples, "the rifles sound different");
    // Bolt impacts: 21 variants.
    assert_eq!(lib.decode_all("imp_weap_ord_exp").unwrap().1.len(), 21);
    // A voice line from global.lvl's streams.
    let (p, vo) = lib.decode_all("imp_off_com_report_captured_commandpost").expect("announcer");
    assert!(lib.params(p).stream.is_some());
    assert_eq!(vo.len(), 3);
    assert!(vo.iter().all(|v| v.seconds() > 0.5 && v.seconds() < 6.0 && v.peak() > 0.05));
    // Footsteps through the foley table.
    let foley = lib.foley(hash("imp_inf_trooper"), hash("terrain_foley")).expect("trooper foley");
    assert_eq!(foley.walk_left, 0x7053_7097);
    let steps = lib.property(foley.run_left).expect("run step");
    assert!(!steps.samples.is_empty());
    eprintln!("decoded in {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
    // The four-channel desert ambience.
    let t = Instant::now();
    let (_, amb) = lib.decode_all("tat_amb_desert").expect("ambience");
    assert_eq!(amb[0].channels, 4);
    assert!((amb[0].seconds() - 118.0).abs() < 3.0, "{}", amb[0].seconds());
    eprintln!("ambience ({:.0} s) decoded in {:.0} ms", amb[0].seconds(), t.elapsed().as_secs_f64() * 1000.0);
}

#[test]
fn clone_wars_rifles_droids_and_foley() {
    let Some(lib) = open("tat2cw") else { return };
    let (_, dc15) = lib.decode_all("rep_weap_inf_rifle_fire").expect("DC-15A fire");
    let (_, e5) = lib.decode_all("cis_weap_inf_rifle_fire").expect("E-5 fire");
    let (_, b2) = lib.decode_all("cis_weap_inf_wrist_blaster_fire").expect("B2 wrist blaster");
    assert_ne!(dc15[0].samples, e5[0].samples);
    // The stock B2 wrist blaster is the E-5's sample.
    assert_eq!(b2[0].samples, e5[0].samples);
    assert_eq!(lib.decode_all("droid_death").unwrap().1.len(), 6);
    assert_eq!(lib.decode_all("rep_inf_com_chatter_wound").unwrap().1.len(), 3);
    assert!(!lib.decode_all("rep_off_com_report_lost_commandpost").unwrap().1.is_empty());
    assert!(!lib.decode_all("cis1_inf_chatter_Grenade").unwrap().1.is_empty());
    for class in ["rep_inf_trooper", "cis_inf_droid", "cis_inf_sbdroid"] {
        let f = lib.foley(hash(class), hash("terrain_foley")).unwrap_or_else(|| panic!("{class} foley"));
        assert!(lib.property(f.run_left).is_some(), "{class}");
    }
    // Music: the Republic's opening segments are in cw_music.
    let p = lib.property(hash("rep_tat_amb_start")).expect("music");
    assert!(p.samples.len() >= 2);
    // Not every listed segment is on the PC disc: the player skips the missing.
    let found: Vec<_> = p.samples.iter().filter_map(|(id, _)| lib.decode(p, *id)).collect();
    eprintln!("rep_tat_amb_start: {} of {} segments present", found.len(), p.samples.len());
    let first = found.into_iter().next().expect("a segment").expect("decodes");
    assert_eq!(first.channels, 2);
    assert!(first.seconds() > 20.0);
}
