//! `gctool soldier`: load a soldier class with the `soldier` crate, run its
//! animator through scenarios and render software preview sheets.
//!
//! `gctool soldier imp_inf_rifleman` prints what was loaded (skeleton,
//! model, clip roles, weapon hardpoints, fitted capsules and how many of
//! their vertices they contain) and writes `<out>/<class>/<scenario>.png`
//! for the scenarios idle, run forward, run diagonally (torso facing
//! forward), strafe, backpedal, crouch-walk, firing while running, aim up
//! and down, reload, jump and death. Each sheet has one column per sampled
//! instant and four rows: front, side (from +X), top (forward up) and
//! three-quarter views, all at one fixed scale. Joints on the `_l_` side
//! are blue, `_r_` red; the weapon is dark green; hitbox capsules are
//! outlined (head magenta, torso orange, limbs yellow); a green line runs
//! from the muzzle along the weapon and a cyan one from the head along the
//! aim the animator was given. Each scenario also prints, per sample, the
//! leg yaw, the angle between the hips and the chest, the weapon's error
//! from the aim and the strongest locomotion clips.
//!
//! First-person sheets (`fp_<scenario>.png`) are drawn from `hp_camera` with
//! the class's `FirstPersonFOV`: idle, run, sprint, fire, reload, jump.
//!
//! `--clip <name>` renders one clip instead (sampled over its length on the
//! bind pose, root motion removed); `humanfp_*` clips render first person.
//!
//! Space is the scene space of the `soldier` crate (the game's own space,
//! right-handed, soldiers facing +Z), so the sheets show exactly what a
//! renderer of that space draws. The front view looks at the soldier's
//! face, so its right hand (and rifle) is on the left of the picture; the
//! first-person sheets look along +Z, so -X is on the right of the screen.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use soldier::math::{Vec3, add, cross, dot, length, normalize_or, scale, sub};
use soldier::{Animator, SoldierAsset, SoldierMotion, ViewmodelAnimator, ViewmodelMotion, Xform, Zone};

#[derive(clap::Args)]
pub struct Args {
    /// Soldier class, e.g. imp_inf_rifleman.
    pub class: String,
    /// Render this clip (name) instead of the scenarios.
    #[arg(long)]
    pub clip: Option<String>,
    /// Output folder; sheets go to <out>/<class>/.
    #[arg(long, default_value = "out/soldier")]
    pub out: PathBuf,
    /// The install's _lvl_pc folder [default: the install found automatically].
    #[arg(long)]
    pub lvl_dir: Option<PathBuf>,
    /// Pixel size of one view.
    #[arg(long, default_value_t = 200)]
    pub size: u32,
    /// Samples per scenario.
    #[arg(long, default_value_t = 6)]
    pub frames: usize,
    /// Hitboxes: equal for every model (the Galactic Civil War) or fitted
    /// to this class's own model (the Clone Wars).
    #[arg(long, value_enum, default_value_t = HitboxArg::Equal)]
    pub hitboxes: HitboxArg,
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum HitboxArg {
    Equal,
    Model,
}

pub fn run(args: Args) -> Result<()> {
    let lvl_dir = crate::input_or_install(args.lvl_dir.clone())?;
    let t0 = std::time::Instant::now();
    let hitboxes = match args.hitboxes {
        HitboxArg::Equal => soldier::HitboxRule::Equal,
        HitboxArg::Model => soldier::HitboxRule::Model,
    };
    let settings = soldier::LoadSettings { hitboxes };
    let asset = soldier::load_soldier_with(&lvl_dir, &args.class, &settings)
        .with_context(|| format!("loading {}", args.class))?;
    println!("loaded {} in {:.0} ms", asset.class, t0.elapsed().as_secs_f64() * 1e3);
    summary(&asset);
    let dir = args.out.join(file_part(&asset.class));
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let cell = args.size.max(64) as usize;
    let frames = args.frames.clamp(1, 16);

    if let Some(clip) = &args.clip {
        return render_clip(&asset, clip, &dir, cell, frames);
    }
    for sc in scenarios() {
        let samples = simulate(&asset, &sc, frames);
        println!("{}:", sc.name);
        for s in &samples {
            println!("  {}", s.report);
        }
        let img = render_sheet(&asset, &samples, cell);
        write_png(&dir.join(format!("{}.png", sc.name)), &img)?;
    }
    if asset.first_person.is_some() {
        for sc in fp_scenarios() {
            let samples = simulate_fp(&asset, &sc, frames);
            let img = render_fp_sheet(&asset, &samples, cell);
            write_png(&dir.join(format!("fp_{}.png", sc.name)), &img)?;
        }
    }
    println!("wrote sheets to {}", dir.display());
    Ok(())
}

fn summary(a: &SoldierAsset) {
    let sk = &a.rig.skeleton;
    let named = sk.joints.iter().filter(|j| !j.name.starts_with("joint_")).count();
    println!("skeleton {}: {} joints ({} named by the model)", sk.name, sk.joints.len(), named);
    println!(
        "model {}: {} parts, {} vertices, {} triangles, {}",
        a.model.name,
        a.model.parts.len(),
        a.model.vertex_count(),
        a.model.triangle_count(),
        if a.model.hard_skinned { "hard-skinned" } else { "weighted" }
    );
    println!("clips: {} bound; missing roles: {:?}", a.rig.library.clips.len(), a.rig.clips.missing());
    // The clip each role plays (a droid's own, layered or human clip), not
    // the human clip of the same role.
    for ((role, _), id) in soldier::clips::THIRD_PERSON_RIFLE.iter().zip(a.rig.clips.ids()).take(9) {
        let from = match a.roles.iter().find(|r| r.role == *role).map(|r| &r.source) {
            Some(soldier::RoleSource::Own(_)) => "own",
            Some(soldier::RoleSource::Layered { .. }) => "own+human",
            Some(soldier::RoleSource::Human(_)) => "human",
            _ => "-",
        };
        if let Some(c) = id.and_then(|i| a.rig.library.get(i)) {
            println!(
                "  {role:<20} {:<42} {from:<9} {:>3} frames, root {:.2} m/s, stride {:.2} m, left step at phase {:.2}",
                c.name,
                c.frame_count,
                c.root_speed(),
                c.stride,
                c.phase_offset
            );
        }
    }
    let side = |v: Option<Vec3>| v.map_or("-".to_owned(), |v| format!("({:+.2}, {:+.2})", v[0], v[2]));
    println!(
        "hit pushes front/back/left/right: {} {} {} {}",
        side(a.rig.hit_push[0]),
        side(a.rig.hit_push[1]),
        side(a.rig.hit_push[2]),
        side(a.rig.hit_push[3])
    );
    println!(
        "death falls forward/backward/left/right: {} {} {} {}",
        side(a.rig.death_fall[0]),
        side(a.rig.death_fall[1]),
        side(a.rig.death_fall[2]),
        side(a.rig.death_fall[3])
    );
    if let Some(w) = &a.weapon {
        let hps: Vec<String> =
            w.hardpoints.iter().map(|h| format!("{} {:?}", h.name, r3(h.transform.translation))).collect();
        println!("weapon {} ({}): {} parts, hardpoints {}", w.class, w.model.name, w.model.parts.len(), hps.join(", "));
    }
    if let Some(fp) = &a.first_person {
        println!(
            "first person {}: {} vertices on {} joints ({}); clips missing {:?}; weapon {}",
            fp.model.name,
            fp.model.vertex_count(),
            fp.rig.skeleton.len(),
            fp.rig.skeleton.joints.iter().map(|j| j.name.as_str()).collect::<Vec<_>>().join(" "),
            fp.rig.clips.missing(),
            fp.weapon.as_ref().map_or("none".to_owned(), |w| w.model.name.clone())
        );
    }
    println!("capsules:");
    for c in &a.hitboxes.capsules {
        println!(
            "  {:<11} on {:<16} r {:.3} m, length {:.3} m, {:?} x{:.2}, contains {:.1}% of {} joint(s)' vertices",
            c.name,
            a.rig.skeleton.joints[c.joint].name,
            c.radius,
            length(sub(c.b, c.a)),
            c.zone,
            c.damage_multiplier,
            c.coverage * 100.0,
            c.fitted_to.len()
        );
    }
    println!("textures: {}", a.textures.keys().cloned().collect::<Vec<_>>().join(", "));
    for w in &a.warnings {
        println!("warning: {w}");
    }
}

fn r3(v: Vec3) -> Vec3 {
    v.map(|x| (x * 1000.0).round() / 1000.0)
}

/// A scripted input over time.
struct Scenario {
    name: &'static str,
    /// Seconds simulated before the first sample.
    warmup: f32,
    /// Seconds between the first and last sample.
    span: f32,
    motion: fn(f32) -> SoldierMotion,
}

const DT: f32 = 1.0 / 60.0;

fn shots_between(t0: f32, t1: f32, rate: f32) -> u32 {
    ((t1 * rate).floor() - (t0 * rate).floor()).max(0.0) as u32
}

fn scenarios() -> Vec<Scenario> {
    vec![
        Scenario { name: "idle", warmup: 0.5, span: 2.3, motion: |_| SoldierMotion::default() },
        Scenario {
            name: "run_forward",
            warmup: 1.0,
            span: 0.6,
            motion: |_| SoldierMotion { velocity: [0.0, 0.0, 7.0], ..Default::default() },
        },
        Scenario {
            name: "run_diagonal",
            warmup: 1.0,
            span: 0.6,
            motion: |_| {
                let d = std::f32::consts::FRAC_1_SQRT_2 * 7.0;
                SoldierMotion { velocity: [d, 0.0, d], aiming: true, ..Default::default() }
            },
        },
        Scenario {
            name: "strafe",
            warmup: 1.0,
            span: 0.6,
            motion: |_| SoldierMotion { velocity: [-5.25, 0.0, 0.0], aiming: true, ..Default::default() },
        },
        Scenario {
            name: "backpedal",
            warmup: 1.0,
            span: 0.8,
            motion: |_| SoldierMotion { velocity: [0.0, 0.0, -4.0], aiming: true, ..Default::default() },
        },
        Scenario {
            name: "backpedal_diagonal",
            warmup: 1.0,
            span: 0.8,
            motion: |_| SoldierMotion { velocity: [-3.0, 0.0, -3.0], aiming: true, ..Default::default() },
        },
        Scenario {
            name: "crouch_walk",
            warmup: 1.0,
            span: 0.9,
            motion: |_| SoldierMotion { velocity: [0.0, 0.0, 2.5], crouch: true, ..Default::default() },
        },
        Scenario {
            name: "fire_running",
            warmup: 1.0,
            span: 0.6,
            motion: |t| SoldierMotion {
                velocity: [0.0, 0.0, 6.0],
                aiming: true,
                shots: shots_between(t - DT, t, 6.0),
                ..Default::default()
            },
        },
        Scenario {
            name: "aim_up_down",
            warmup: 0.5,
            span: 2.0,
            motion: |t| SoldierMotion {
                aim_pitch: ((t - 0.5) / 2.0 * 2.0 - 1.0).clamp(-1.0, 1.0) * 70f32.to_radians(),
                aiming: true,
                ..Default::default()
            },
        },
        Scenario {
            name: "sprint",
            warmup: 1.0,
            span: 0.47,
            motion: |_| SoldierMotion { velocity: [0.0, 0.0, 10.5], sprint: true, ..Default::default() },
        },
        Scenario {
            name: "reload",
            warmup: 0.0,
            span: 1.6,
            motion: |t| SoldierMotion { reloading: t < 1.5, ..Default::default() },
        },
        Scenario {
            name: "turn_in_place",
            warmup: 0.2,
            span: 1.0,
            // The capsule turns 120 degrees over 0.4 s, then stops.
            motion: |t| SoldierMotion { body_yaw: (t.clamp(0.2, 0.6) - 0.2) / 0.4 * 2.1, ..Default::default() },
        },
        Scenario {
            name: "jump",
            warmup: 0.3,
            span: 1.4,
            motion: |t| {
                let air = (0.3..1.1).contains(&t);
                let vy = if air { 4.0 - 9.8 * (t - 0.3) } else { 0.0 };
                SoldierMotion { velocity: [0.0, vy, 3.0], airborne: air, ..Default::default() }
            },
        },
        Scenario {
            name: "hit_reactions",
            warmup: 0.2,
            span: 1.0,
            motion: |t| {
                let hit = (t - 0.2).abs() < DT * 0.5;
                SoldierMotion { hit: hit.then_some([0.0, 0.0, -1.0]), aiming: true, ..Default::default() }
            },
        },
        Scenario {
            name: "death",
            warmup: 0.0,
            span: 1.5,
            motion: |t| SoldierMotion {
                velocity: if t < 0.05 { [0.0, 0.0, 3.0] } else { [0.0; 3] },
                hit: (t < DT).then_some([0.0, 0.0, -1.0]),
                dead: t >= DT,
                ..Default::default()
            },
        },
    ]
}

/// One sampled instant.
struct Sample {
    time: f32,
    model: Vec<Xform>,
    aim: Vec3,
    velocity: Vec3,
    report: String,
}

fn yaw_of(v: Vec3) -> f32 {
    v[0].atan2(v[2])
}

/// Which way a body part faces, degrees of yaw from +Z, measured from the
/// line between a left and a right joint and zeroed on the bind pose.
fn facing(a: &SoldierAsset, model: &[Xform], left: &str, right: &str) -> f32 {
    let sk = &a.rig.skeleton;
    let (Some(l), Some(r)) = (sk.find(left), sk.find(right)) else { return f32::NAN };
    let yaw = |pl: Vec3, pr: Vec3| {
        let across = sub(pl, pr);
        yaw_of(cross(across, [0.0, 1.0, 0.0]))
    };
    let bind = yaw(sk.joints[l].bind_model.translation, sk.joints[r].bind_model.translation);
    soldier::math::wrap_angle(yaw(model[l].translation, model[r].translation) - bind).to_degrees()
}

fn simulate(a: &SoldierAsset, sc: &Scenario, frames: usize) -> Vec<Sample> {
    let mut anim = Animator::new(soldier::AnimatorConfig { reload_time: 1.5, ..Default::default() });
    let total = sc.warmup + sc.span;
    let steps = (total / DT).round() as usize;
    let sample_at: Vec<usize> = (0..frames)
        .map(|i| {
            let t = sc.warmup + if frames == 1 { 0.0 } else { sc.span * i as f32 / (frames - 1) as f32 };
            (t / DT).round() as usize
        })
        .collect();
    let mut out = Vec::new();
    for step in 0..=steps {
        let t = step as f32 * DT;
        let m = (sc.motion)(t);
        anim.update(&a.rig, DT, &m);
        if sample_at.contains(&step) {
            let model = anim.model_pose().to_vec();
            let k = &a.rig.joints;
            let hips = facing(a, &model, "bone_l_thigh", "bone_r_thigh");
            let chest = facing(a, &model, "bone_l_upperarm", "bone_r_upperarm");
            let weapon_err = k.weapon.map_or(0.0, |w| {
                let d = normalize_or(model[w].rotate(a.rig.weapon_forward), [0.0, 0.0, 1.0]);
                dot(d, anim.aim_direction()).clamp(-1.0, 1.0).acos().to_degrees()
            });
            let mut ws = anim.weights().base.clone();
            ws.sort_by(|x, y| y.1.total_cmp(&x.1));
            let names: Vec<String> = ws
                .iter()
                .take(3)
                .map(|(id, w)| {
                    let n = id.and_then(|i| a.rig.library.get(i)).map_or("bind", |c| c.name.as_str());
                    format!("{}:{w:.2}", n.trim_start_matches("human_rifle_"))
                })
                .collect();
            let l = anim.weights();
            let report = format!(
                "t {t:4.2}s legs {:+5.0} deg, hips face {:+5.0} chest {:+5.0}, weapon off aim {:4.1} deg, rate {:.2}/s | {} | turn {:.2} air {:.2} land {:.2} reload {:.2} shoot {:.2} hit {:.2} death {:.2}",
                anim.leg_yaw().to_degrees(),
                hips,
                chest,
                weapon_err,
                anim.cycle_rate(),
                names.join(" "),
                l.turn,
                l.air,
                l.land,
                l.reload,
                l.shoot,
                l.hit,
                l.death
            );
            out.push(Sample { time: t, model, aim: anim.aim_direction(), velocity: m.velocity, report });
        }
    }
    out
}

/// An RGB image with a depth buffer.
struct Canvas {
    width: usize,
    height: usize,
    rgb: Vec<u8>,
    depth: Vec<f32>,
    /// Opacity of lines.
    mix: f32,
}

impl Canvas {
    fn new(width: usize, height: usize, cell: usize) -> Canvas {
        let mut c = Canvas {
            width,
            height,
            rgb: vec![0; width * height * 3],
            depth: vec![f32::NEG_INFINITY; width * height],
            mix: 1.0,
        };
        for y in 0..height {
            for x in 0..width {
                let edge = x % cell == 0 || y % cell == 0;
                let i = (y * width + x) * 3;
                c.rgb[i..i + 3].copy_from_slice(if edge { &[60, 62, 70] } else { &[28, 30, 36] });
            }
        }
        c
    }

    fn put(&mut self, x: i32, y: i32, c: [u8; 3]) {
        if x >= 0 && y >= 0 && (x as usize) < self.width && (y as usize) < self.height {
            let i = (y as usize * self.width + x as usize) * 3;
            self.rgb[i..i + 3].copy_from_slice(&c);
        }
    }

    /// A depth-tested triangle in pixel coordinates (z: larger is nearer),
    /// clipped to the cell at `clip`.
    fn tri(&mut self, t: [Vec3; 3], rgb: [u8; 3], clip: (usize, usize, usize)) {
        let [a, b, c] = t;
        let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if area.abs() < 1e-9 || !t.iter().flatten().all(|v| v.is_finite()) {
            return;
        }
        let (cx, cy, cs) = clip;
        let x0 = (a[0].min(b[0]).min(c[0]).floor().max(cx as f32 + 1.0)) as usize;
        let x1 = (a[0].max(b[0]).max(c[0]).ceil().min((cx + cs - 1) as f32)).max(0.0) as usize;
        let y0 = (a[1].min(b[1]).min(c[1]).floor().max(cy as f32 + 1.0)) as usize;
        let y1 = (a[1].max(b[1]).max(c[1]).ceil().min((cy + cs - 1) as f32)).max(0.0) as usize;
        for y in y0..=y1.min(self.height - 1) {
            for x in x0..=x1.min(self.width - 1) {
                let p = [x as f32 + 0.5, y as f32 + 0.5];
                let w0 = ((b[0] - p[0]) * (c[1] - p[1]) - (b[1] - p[1]) * (c[0] - p[0])) / area;
                let w1 = ((c[0] - p[0]) * (a[1] - p[1]) - (c[1] - p[1]) * (a[0] - p[0])) / area;
                let w2 = 1.0 - w0 - w1;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let z = w0 * a[2] + w1 * b[2] + w2 * c[2];
                let i = y * self.width + x;
                if z > self.depth[i] {
                    self.depth[i] = z;
                    self.rgb[i * 3..i * 3 + 3].copy_from_slice(&rgb);
                }
            }
        }
    }

    fn line(&mut self, a: [f32; 2], b: [f32; 2], c: [u8; 3], clip: (usize, usize, usize)) {
        let n = ((b[0] - a[0]).abs().max((b[1] - a[1]).abs()).ceil() as usize).clamp(1, 4000);
        let (cx, cy, cs) = clip;
        for i in 0..=n {
            let t = i as f32 / n as f32;
            let (x, y) = (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
            if x > cx as f32 && y > cy as f32 && x < (cx + cs) as f32 && y < (cy + cs) as f32 {
                let i = (y as usize * self.width + x as usize) * 3;
                let m = self.mix;
                let px: [u8; 3] =
                    std::array::from_fn(|k| (f32::from(self.rgb[i + k]) * (1.0 - m) + f32::from(c[k]) * m) as u8);
                self.put(x as i32, y as i32, px);
            }
        }
    }

    fn circle(&mut self, c: [f32; 2], r: f32, col: [u8; 3], clip: (usize, usize, usize)) {
        let n = ((r * 6.0).ceil() as usize).clamp(12, 256);
        for i in 0..n {
            let (a0, a1) =
                (i as f32 / n as f32 * std::f32::consts::TAU, (i + 1) as f32 / n as f32 * std::f32::consts::TAU);
            self.line(
                [c[0] + r * a0.cos(), c[1] + r * a0.sin()],
                [c[0] + r * a1.cos(), c[1] + r * a1.sin()],
                col,
                clip,
            );
        }
    }

    /// Text at 1x scale, top-left at (x, y).
    fn text(&mut self, x: i32, y: i32, s: &str, c: [u8; 3]) {
        for (i, ch) in s.chars().enumerate() {
            for (row, bits) in glyph(ch).iter().enumerate() {
                for col in 0..5 {
                    if bits & (0x10 >> col) != 0 {
                        self.put(x + i as i32 * 6 + col, y + row as i32, c);
                    }
                }
            }
        }
    }
}

/// View bases (right, up, toward the viewer): front, side (from the model's
/// right, which is -X as it faces +Z, like `gctool anim`), top, three-quarter.
fn views() -> [[Vec3; 3]; 4] {
    let (yaw, pitch) = (35f32.to_radians(), 20f32.to_radians());
    let toward = [yaw.sin() * pitch.cos(), pitch.sin(), yaw.cos() * pitch.cos()];
    let right = normalize_or(cross([0.0, 1.0, 0.0], toward), [1.0, 0.0, 0.0]);
    [
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]],
        [[-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]],
        [right, cross(toward, right), toward],
    ]
}

const VIEW_NAMES: [&str; 4] = ["front", "side", "top", "3/4"];

fn side_color(name: &str) -> [f32; 3] {
    let n = name.to_ascii_lowercase();
    if n.contains("_l_") {
        [0.4, 0.6, 1.0]
    } else if n.contains("_r_") {
        [1.0, 0.45, 0.4]
    } else {
        [0.82, 0.82, 0.78]
    }
}

fn zone_color(z: Zone) -> [u8; 3] {
    match z {
        Zone::Head => [255, 60, 255],
        Zone::Torso => [255, 160, 40],
        Zone::Limb => [240, 230, 60],
    }
}

/// Coloured world-space triangles of the posed soldier and its weapon.
fn soldier_triangles(a: &SoldierAsset, model: &[Xform]) -> Vec<([Vec3; 3], [f32; 3])> {
    let skin = a.rig.skeleton.skinning_matrices(model);
    let posed = a.model.skin_positions(&skin);
    let mut out = Vec::new();
    for (part, pos) in a.model.parts.iter().zip(&posed) {
        for t in part.mesh.indices.as_chunks::<3>().0 {
            let get = |i: u32| pos.get(i as usize).copied();
            let (Some(p0), Some(p1), Some(p2)) = (get(t[0]), get(t[1]), get(t[2])) else { continue };
            let j = part.joints.get(t[0] as usize).map_or(0, |j| usize::from(j[0]));
            let color = a.rig.skeleton.joints.get(j).map_or([0.8; 3], |j| side_color(&j.name));
            out.push(([p0, p1, p2], color));
        }
    }
    if let Some(w) = &a.weapon {
        let place = w.placement(model);
        for part in &w.model.parts {
            for t in part.indices.as_chunks::<3>().0 {
                let get = |i: u32| part.positions.get(i as usize).map(|&p| place.apply(p));
                if let (Some(p0), Some(p1), Some(p2)) = (get(t[0]), get(t[1]), get(t[2])) {
                    out.push(([p0, p1, p2], [0.3, 0.55, 0.35]));
                }
            }
        }
    }
    out
}

/// World span of a view cell, metres.
const SPAN: f32 = 2.7;

fn render_sheet(a: &SoldierAsset, samples: &[Sample], cell: usize) -> Canvas {
    let views = views();
    let (w, h) = (cell * samples.len().max(1), cell * views.len());
    let mut img = Canvas::new(w, h, cell);
    let px_per_m = (cell as f32 - 12.0) / SPAN;
    for (fi, s) in samples.iter().enumerate() {
        let tris = soldier_triangles(a, &s.model);
        let caps = a.hitboxes.pose(&s.model, &Xform::IDENTITY);
        let muzzle = a
            .weapon
            .as_ref()
            .map(|wm| {
                let place = wm.placement(&s.model);
                let start = place.apply(wm.muzzle().map_or([0.0; 3], |m| m.translation));
                (start, place.rotate(a.rig.weapon_forward))
            })
            .or_else(|| {
                // A gun that is part of the body (the B2's wrist blaster).
                a.body_fire_point.map(|f| {
                    let place = f.placement(&s.model);
                    (place.translation, place.rotate([0.0, 0.0, 1.0]))
                })
            });
        let head = a.rig.joints.head.map(|j| s.model[j].translation);
        for (vi, view) in views.iter().enumerate() {
            let clip = (fi * cell, vi * cell, cell);
            let center: Vec3 = if vi == 2 { [0.0, 0.0, 0.0] } else { [0.0, 0.95, 0.0] };
            let half = cell as f32 * 0.5;
            let proj = |p: Vec3| -> Vec3 {
                let d = sub(p, center);
                [
                    clip.0 as f32 + half + dot(d, view[0]) * px_per_m,
                    clip.1 as f32 + half - dot(d, view[1]) * px_per_m,
                    dot(d, view[2]),
                ]
            };
            let light = normalize_or([0.3, 0.6, 0.75], [0.0, 1.0, 0.0]);
            for (t, color) in &tris {
                let n = normalize_or(cross(sub(t[1], t[0]), sub(t[2], t[0])), [0.0, 1.0, 0.0]);
                let lit = 0.35 + 0.65 * dot(n, light).abs();
                let rgb = color.map(|c| (c * lit * 255.0).clamp(0.0, 255.0) as u8);
                img.tri(t.map(proj), rgb, clip);
            }
            img.mix = 0.5;
            for c in &caps.capsules {
                let (pa, pb) = (proj(c.a), proj(c.b));
                let r = c.radius * px_per_m;
                let col = zone_color(c.zone);
                img.circle([pa[0], pa[1]], r, col, clip);
                img.circle([pb[0], pb[1]], r, col, clip);
                let d = [pb[0] - pa[0], pb[1] - pa[1]];
                let l = (d[0] * d[0] + d[1] * d[1]).sqrt();
                if l > 0.5 {
                    let nrm = [-d[1] / l * r, d[0] / l * r];
                    img.line([pa[0] + nrm[0], pa[1] + nrm[1]], [pb[0] + nrm[0], pb[1] + nrm[1]], col, clip);
                    img.line([pa[0] - nrm[0], pa[1] - nrm[1]], [pb[0] - nrm[0], pb[1] - nrm[1]], col, clip);
                }
            }
            img.mix = 1.0;
            let v = [s.velocity[0], 0.0, s.velocity[2]];
            if vi == 2 && length(v) > 0.1 {
                // Direction of travel, from the feet.
                let (p0, p1) = (proj([0.0; 3]), proj(scale(normalize_or(v, [0.0; 3]), 1.1)));
                img.line([p0[0], p0[1]], [p1[0], p1[1]], [255, 255, 255], clip);
            }
            if let Some((start, dir)) = muzzle {
                let (p0, p1) = (proj(start), proj(add(start, scale(dir, 1.2))));
                img.line([p0[0], p0[1]], [p1[0], p1[1]], [60, 255, 90], clip);
            }
            if let Some(hd) = head {
                let (p0, p1) = (proj(hd), proj(add(hd, scale(s.aim, 1.2))));
                img.line([p0[0], p0[1]], [p1[0], p1[1]], [60, 220, 255], clip);
            }
            img.text(clip.0 as i32 + 4, clip.1 as i32 + 4, VIEW_NAMES[vi], [150, 150, 160]);
            if vi == 0 {
                img.text(clip.0 as i32 + 4, clip.1 as i32 + 14, &format!("t {:.2}", s.time), [200, 200, 210]);
            }
        }
    }
    img
}

/// A scripted viewmodel input.
struct FpScenario {
    name: &'static str,
    warmup: f32,
    span: f32,
    motion: fn(f32) -> ViewmodelMotion,
}

fn fp_scenarios() -> Vec<FpScenario> {
    vec![
        FpScenario { name: "idle", warmup: 0.2, span: 3.0, motion: |_| ViewmodelMotion::default() },
        FpScenario {
            name: "run",
            warmup: 0.5,
            span: 0.67,
            motion: |_| ViewmodelMotion { speed: 7.0, ..Default::default() },
        },
        FpScenario {
            name: "sprint",
            warmup: 0.5,
            span: 0.6,
            motion: |_| ViewmodelMotion { speed: 10.5, sprint: true, ..Default::default() },
        },
        FpScenario {
            name: "fire",
            warmup: 0.2,
            span: 0.5,
            motion: |t| ViewmodelMotion { shots: shots_between(t - DT, t, 6.0), aiming: true, ..Default::default() },
        },
        FpScenario {
            name: "reload",
            warmup: 0.0,
            span: 1.6,
            motion: |t| ViewmodelMotion { reloading: t < 1.5, ..Default::default() },
        },
        FpScenario {
            name: "jump",
            warmup: 0.2,
            span: 1.2,
            motion: |t| ViewmodelMotion { airborne: (0.2..0.9).contains(&t), ..Default::default() },
        },
    ]
}

struct FpSample {
    time: f32,
    camera_space: Vec<Xform>,
}

fn simulate_fp(a: &SoldierAsset, sc: &FpScenario, frames: usize) -> Vec<FpSample> {
    let Some(fp) = &a.first_person else { return Vec::new() };
    let mut anim = ViewmodelAnimator::new(soldier::ViewmodelConfig::default());
    let steps = ((sc.warmup + sc.span) / DT).round() as usize;
    let at: Vec<usize> = (0..frames)
        .map(|i| {
            ((sc.warmup + if frames == 1 { 0.0 } else { sc.span * i as f32 / (frames - 1) as f32 }) / DT).round()
                as usize
        })
        .collect();
    let mut out = Vec::new();
    for step in 0..=steps {
        let t = step as f32 * DT;
        anim.update(&fp.rig, DT, &(sc.motion)(t));
        if at.contains(&step) {
            out.push(FpSample { time: t, camera_space: anim.camera_space(&fp.rig) });
        }
    }
    out
}

fn render_fp_sheet(a: &SoldierAsset, samples: &[FpSample], cell: usize) -> Canvas {
    let Some(fp) = &a.first_person else { return Canvas::new(cell, cell, cell) };
    let (w, h) = (cell * samples.len().max(1), cell);
    let mut img = Canvas::new(w, h, cell);
    let fov = a.odf.first_person_fov.unwrap_or(65.0).clamp(30.0, 120.0).to_radians();
    let focal = cell as f32 * 0.5 / (fov * 0.5).tan();
    for (fi, s) in samples.iter().enumerate() {
        let clip = (fi * cell, 0, cell);
        let skin = fp.rig.skeleton.skinning_matrices(&s.camera_space);
        let posed = fp.model.skin_positions(&skin);
        let mut tris: Vec<([Vec3; 3], [f32; 3])> = Vec::new();
        for (part, pos) in fp.model.parts.iter().zip(&posed) {
            for t in part.mesh.indices.as_chunks::<3>().0 {
                let get = |i: u32| pos.get(i as usize).copied();
                let (Some(p0), Some(p1), Some(p2)) = (get(t[0]), get(t[1]), get(t[2])) else { continue };
                let j = part.joints.get(t[0] as usize).map_or(0, |j| usize::from(j[0]));
                let color = fp.rig.skeleton.joints.get(j).map_or([0.8; 3], |j| side_color(&j.name));
                tris.push(([p0, p1, p2], color));
            }
        }
        if let Some(wm) = &fp.weapon {
            let place = wm.placement(&s.camera_space);
            for part in &wm.model.parts {
                for t in part.indices.as_chunks::<3>().0 {
                    let get = |i: u32| part.positions.get(i as usize).map(|&p| place.apply(p));
                    if let (Some(p0), Some(p1), Some(p2)) = (get(t[0]), get(t[1]), get(t[2])) {
                        tris.push(([p0, p1, p2], [0.3, 0.55, 0.35]));
                    }
                }
            }
        }
        let half = cell as f32 * 0.5;
        // Camera looks along +Z with +Y up; in a right-handed frame its right is -X.
        let proj = |p: Vec3| -> Option<Vec3> {
            (p[2] > 0.02).then(|| [clip.0 as f32 + half - p[0] / p[2] * focal, half - p[1] / p[2] * focal, 1.0 / p[2]])
        };
        let light = normalize_or([0.3, 0.6, -0.75], [0.0, 1.0, 0.0]);
        for (t, color) in &tris {
            let (Some(a0), Some(a1), Some(a2)) = (proj(t[0]), proj(t[1]), proj(t[2])) else { continue };
            let n = normalize_or(cross(sub(t[1], t[0]), sub(t[2], t[0])), [0.0, 1.0, 0.0]);
            let lit = 0.35 + 0.65 * dot(n, light).abs();
            img.tri([a0, a1, a2], color.map(|c| (c * lit * 255.0).clamp(0.0, 255.0) as u8), clip);
        }
        // Crosshair.
        let c = [clip.0 as f32 + half, half];
        img.line([c[0] - 5.0, c[1]], [c[0] + 5.0, c[1]], [60, 220, 255], clip);
        img.line([c[0], c[1] - 5.0], [c[0], c[1] + 5.0], [60, 220, 255], clip);
        img.text(clip.0 as i32 + 4, 4, &format!("t {:.2}", s.time), [200, 200, 210]);
    }
    img
}

fn render_clip(a: &SoldierAsset, name: &str, dir: &Path, cell: usize, frames: usize) -> Result<()> {
    if name.to_ascii_lowercase().starts_with("humanfp") {
        let fp = a.first_person.as_ref().context("this class has no first-person rig")?;
        let id = fp.rig.library.find(name).with_context(|| format!("no first-person clip {name}"))?;
        let clip = &fp.rig.library.clips[id];
        let bind = fp.rig.skeleton.bind_pose();
        let samples: Vec<FpSample> = (0..frames)
            .map(|i| {
                let t = clip.duration() * i as f32 / (frames.max(2) - 1) as f32;
                let model = fp.rig.skeleton.model_transforms(&clip.pose(t, false, &bind));
                let cam = fp.rig.camera.map_or(Xform::IDENTITY, |c| model[c].inverse());
                FpSample { time: t, camera_space: model.iter().map(|m| cam.then(m)).collect() }
            })
            .collect();
        let img = render_fp_sheet(a, &samples, cell);
        return write_png(&dir.join(format!("{}.png", file_part(name))), &img);
    }
    let id = a.rig.library.find(name).with_context(|| format!("no clip {name}"))?;
    let clip = &a.rig.library.clips[id];
    println!(
        "{}: {} frames, {:.2} s, root {:.2} m/s (removed), cycle {}, left step at phase {:.2}",
        clip.name,
        clip.frame_count,
        clip.duration(),
        clip.root_speed(),
        clip.cycle,
        clip.phase_offset
    );
    let bind = a.rig.skeleton.bind_pose();
    let samples: Vec<Sample> = (0..frames)
        .map(|i| {
            let t = clip.duration() * i as f32 / (frames.max(2) - 1) as f32;
            let model = a.rig.skeleton.model_transforms(&clip.pose(t, false, &bind));
            Sample { time: t, model, aim: [0.0, 0.0, 1.0], velocity: [0.0; 3], report: String::new() }
        })
        .collect();
    ensure!(!samples.is_empty(), "no samples");
    let img = render_sheet(a, &samples, cell);
    write_png(&dir.join(format!("{}.png", file_part(name))), &img)
}

fn file_part(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c.to_ascii_lowercase() } else { '_' })
        .collect()
}

fn write_png(path: &Path, img: &Canvas) -> Result<()> {
    let file = std::fs::File::create(path).with_context(|| format!("creating {}", path.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), img.width as u32, img.height as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&img.rgb)?;
    Ok(())
}

/// A 5x7 bitmap glyph, one byte per row, bit 4 leftmost (the table of
/// `gctool galaxy`). Unknown characters draw as a box.
fn glyph(c: char) -> [u8; 7] {
    match c.to_ascii_lowercase() {
        '0' => [0x0e, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0e],
        '1' => [0x04, 0x0c, 0x04, 0x04, 0x04, 0x04, 0x0e],
        '2' => [0x0e, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1f],
        '3' => [0x1f, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0e],
        '4' => [0x02, 0x06, 0x0a, 0x12, 0x1f, 0x02, 0x02],
        '5' => [0x1f, 0x10, 0x1e, 0x01, 0x01, 0x11, 0x0e],
        '6' => [0x06, 0x08, 0x10, 0x1e, 0x11, 0x11, 0x0e],
        '7' => [0x1f, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0e, 0x11, 0x11, 0x0e, 0x11, 0x11, 0x0e],
        '9' => [0x0e, 0x11, 0x11, 0x0f, 0x01, 0x02, 0x0c],
        'a' => [0x00, 0x00, 0x0e, 0x01, 0x0f, 0x11, 0x0f],
        'b' => [0x10, 0x10, 0x16, 0x19, 0x11, 0x11, 0x1e],
        'c' => [0x00, 0x00, 0x0e, 0x10, 0x10, 0x11, 0x0e],
        'd' => [0x01, 0x01, 0x0d, 0x13, 0x11, 0x11, 0x0f],
        'e' => [0x00, 0x00, 0x0e, 0x11, 0x1f, 0x10, 0x0e],
        'f' => [0x06, 0x09, 0x08, 0x1c, 0x08, 0x08, 0x08],
        'g' => [0x00, 0x0f, 0x11, 0x11, 0x0f, 0x01, 0x0e],
        'h' => [0x10, 0x10, 0x16, 0x19, 0x11, 0x11, 0x11],
        'i' => [0x04, 0x00, 0x0c, 0x04, 0x04, 0x04, 0x0e],
        'j' => [0x02, 0x00, 0x06, 0x02, 0x02, 0x12, 0x0c],
        'k' => [0x10, 0x10, 0x12, 0x14, 0x18, 0x14, 0x12],
        'l' => [0x0c, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0e],
        'm' => [0x00, 0x00, 0x1a, 0x15, 0x15, 0x11, 0x11],
        'n' => [0x00, 0x00, 0x16, 0x19, 0x11, 0x11, 0x11],
        'o' => [0x00, 0x00, 0x0e, 0x11, 0x11, 0x11, 0x0e],
        'p' => [0x00, 0x00, 0x1e, 0x11, 0x1e, 0x10, 0x10],
        'q' => [0x00, 0x00, 0x0d, 0x13, 0x0f, 0x01, 0x01],
        'r' => [0x00, 0x00, 0x16, 0x19, 0x10, 0x10, 0x10],
        's' => [0x00, 0x00, 0x0e, 0x10, 0x0e, 0x01, 0x1e],
        't' => [0x08, 0x08, 0x1c, 0x08, 0x08, 0x09, 0x06],
        'u' => [0x00, 0x00, 0x11, 0x11, 0x11, 0x13, 0x0d],
        'v' => [0x00, 0x00, 0x11, 0x11, 0x11, 0x0a, 0x04],
        'w' => [0x00, 0x00, 0x11, 0x11, 0x15, 0x15, 0x0a],
        'x' => [0x00, 0x00, 0x11, 0x0a, 0x04, 0x0a, 0x11],
        'y' => [0x00, 0x00, 0x11, 0x11, 0x0f, 0x01, 0x0e],
        'z' => [0x00, 0x00, 0x1f, 0x02, 0x04, 0x08, 0x1f],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1f],
        '-' => [0x00, 0x00, 0x00, 0x1f, 0x00, 0x00, 0x00],
        '+' => [0x00, 0x04, 0x04, 0x1f, 0x04, 0x04, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0c, 0x0c],
        '/' => [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10],
        ' ' => [0; 7],
        _ => [0x1f, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1f],
    }
}
