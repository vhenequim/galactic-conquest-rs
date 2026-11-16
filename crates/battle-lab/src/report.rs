//! Readable tables of a run's reports (`battle-lab summary`): who wins,
//! how long matches last, how fast soldiers die, and per team the accuracy
//! by range, the headshot share, the time from the first hit to death, the
//! share of kills by a single bolt, the reaction time and how often its bots
//! stood still when they fired; per class (the Clone Wars' clone, B1 and
//! B2) kills, deaths, headshots and the first hit to death (gate C4); the
//! ticket loss per minute and the alive-on-field ratio (gate C8).
//! [`summary_by_posts`] adds one summary per post set. Markdown, so a run
//! can be pasted into notes as it is.

use battle_sim::classes::ClassSpec;
use battle_sim::gunplay::{CASES, REACT_SECONDS, TORSO_RADIUS, bench};

use crate::MatchReport;
use crate::metrics::{BAND_NAMES, median};

fn pct(v: Option<f32>) -> String {
    v.map_or("-".into(), |x| format!("{:.1}%", x * 100.0))
}

/// A short name for a class: `clone`, `B1`, `B2`, else the class name.
pub fn class_label(class: &str) -> &str {
    match class {
        "rep_inf_ep3_rifleman" => "clone",
        "cis_inf_marine" => "B1",
        "cis_inf_rifleman" => "B2",
        c => c,
    }
}

/// The post sets of a run's reports, in order of first appearance.
pub fn post_sets(reports: &[MatchReport]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for r in reports {
        if !out.iter().any(|p| p == r.post_set()) {
            out.push(r.post_set().to_owned());
        }
    }
    out
}

/// The summary of a run, then (when it has both post sets) one summary per
/// post set.
pub fn summary_by_posts(title: &str, reports: &[MatchReport]) -> String {
    let mut out = summary(title, reports);
    let sets = post_sets(reports);
    if sets.len() > 1 {
        for set in sets {
            let some: Vec<MatchReport> = reports.iter().filter(|r| r.post_set() == set).cloned().collect();
            out.push('\n');
            out.push_str(&summary(&format!("{title}, {set} posts"), &some));
        }
    }
    out
}

/// Ticket loss per minute of each team slot (mean over the matches that
/// know their starting tickets), in whole tickets.
pub fn ticket_loss_per_minute(reports: &[MatchReport]) -> [Option<f32>; 2] {
    std::array::from_fn(|slot| {
        let v: Vec<f32> = reports
            .iter()
            .filter_map(|r| {
                let t = r.teams.get(slot).filter(|t| t.tickets_start > 0)?;
                let lost = (2 * t.tickets_start).saturating_sub(t.tickets_left_halves) as f32 / 2.0;
                Some(lost / (r.duration_s / 60.0).max(1e-3))
            })
            .collect();
        (!v.is_empty()).then(|| v.iter().sum::<f32>() / v.len() as f32)
    })
}

/// The alive-on-field ratio (gate C8): per match, the time-averaged
/// soldiers alive of team 2 over team 1's; the mean over matches.
pub fn alive_ratio(reports: &[MatchReport]) -> Option<f32> {
    let v: Vec<f32> = reports
        .iter()
        .filter_map(|r| {
            let [a, b] = r.metrics.mean_alive();
            (a > 0.0).then(|| b / a)
        })
        .collect();
    (!v.is_empty()).then(|| v.iter().sum::<f32>() / v.len() as f32)
}

/// The per-class table: kills, deaths, headshots, headshots per target
/// class and the first hit to death of the class's deaths (gate C4).
fn class_table(reports: &[MatchReport]) -> String {
    use crate::metrics::ClassMetrics;
    let mut by: std::collections::BTreeMap<String, ClassMetrics> = Default::default();
    for r in reports {
        for (name, c) in &r.metrics.classes {
            let e = by.entry(name.clone()).or_insert_with(|| ClassMetrics { team: c.team, ..Default::default() });
            e.soldiers += c.soldiers;
            e.kills += c.kills;
            e.deaths += c.deaths;
            e.shots += c.shots;
            e.hits += c.hits;
            e.headshots += c.headshots;
            for (k, v) in &c.hits_on {
                let x = e.hits_on.entry(k.clone()).or_default();
                x[0] += v[0];
                x[1] += v[1];
            }
            e.first_hit_to_death.extend(&c.first_hit_to_death);
        }
    }
    if by.is_empty() {
        return String::new();
    }
    let n = reports.len() as f32;
    let side =
        |team: u8| reports[0].teams.iter().find(|t| t.team == team).map_or(format!("team {team}"), |t| t.side.clone());
    let mut out = String::from(
        "\n| class | team | soldiers | kills/match | deaths/match | K/D | accuracy | headshots | headshots by target \
         | first hit to death (median, as victim) | deaths timed |\n|---|---|---|---|---|---|---|---|---|---|---|\n",
    );
    let mut rows: Vec<(&String, &ClassMetrics)> = by.iter().collect();
    rows.sort_by_key(|(name, c)| (c.team, (*name).clone()));
    for (name, c) in rows {
        let on: Vec<String> = c
            .hits_on
            .iter()
            .map(|(k, v)| format!("{} {}", class_label(k), pct((v[0] > 0).then(|| v[1] as f32 / v[0] as f32))))
            .collect();
        out.push_str(&format!(
            "| {} | {} | {:.0} | {:.1} | {:.1} | {:.2} | {} | {} | {} | {} | {} |\n",
            class_label(name),
            side(c.team),
            c.soldiers as f32 / n,
            c.kills as f32 / n,
            c.deaths as f32 / n,
            c.kills as f32 / c.deaths.max(1) as f32,
            pct((c.shots > 0).then(|| c.hits as f32 / c.shots as f32)),
            pct(c.headshot_share()),
            if on.is_empty() { "-".to_string() } else { on.join(", ") },
            median(&c.first_hit_to_death).map_or("-".into(), |m| format!("{m:.2} s")),
            c.first_hit_to_death.len(),
        ));
    }
    out
}

/// The summary of one run (several seeds of one setting).
pub fn summary(title: &str, reports: &[MatchReport]) -> String {
    let mut out = format!("### {title}\n\n");
    if reports.is_empty() {
        out.push_str("no matches\n");
        return out;
    }
    let n = reports.len() as f32;
    let wins = |k: u8| reports.iter().filter(|r| r.winner == format!("team {k}")).count();
    let durations: Vec<f32> = reports.iter().map(|r| r.duration_s / 60.0).collect();
    let minutes: f32 = durations.iter().sum();
    let kills: u32 = reports.iter().map(|r| r.metrics.teams.iter().map(|t| t.kills).sum::<u32>()).sum();
    let audit: Vec<usize> = reports.iter().map(|r| r.metrics.omniscience_shots.len()).collect();
    let notes: u32 = reports.iter().map(|r| r.metrics.omniscience_notes).sum();
    let captures: u32 = reports.iter().map(|r| r.metrics.captures).sum();
    let side = |slot: usize| reports[0].teams.get(slot).map_or(format!("team {}", slot + 1), |t| t.side.clone());
    out.push_str(&format!(
        "{} matches; wins {} {:.0}%, {} {:.0}%, other {:.0}%; median match {:.1} min (mean {:.1}); \
         {:.1} kills per minute; captures {:.1} per match ({:.2} per minute); omniscience audit {:.1} shots \
         per match (most {}), notes {}\n\n",
        reports.len(),
        side(0),
        100.0 * wins(1) as f32 / n,
        side(1),
        100.0 * wins(2) as f32 / n,
        100.0 * (reports.len() - wins(1) - wins(2)) as f32 / n,
        median(&durations).unwrap_or(0.0),
        minutes / n,
        kills as f32 / minutes.max(1e-3),
        captures as f32 / n,
        captures as f32 / minutes.max(1e-3),
        audit.iter().sum::<usize>() as f32 / n,
        audit.iter().max().copied().unwrap_or(0),
        notes,
    ));
    out.push_str("| team | level | kills/match | K/D | accuracy |");
    for b in BAND_NAMES {
        out.push_str(&format!(" acc {b} m |"));
    }
    out.push_str(" headshots | first hit to death (median) | one-bolt kills | reaction (median) | stopped |");
    for b in BAND_NAMES {
        out.push_str(&format!(" stopped {b} m |"));
    }
    out.push('\n');
    out.push_str(&"|---".repeat(5 + 2 * BAND_NAMES.len() + 5));
    out.push_str("|\n");
    for slot in 0..2 {
        let teams = reports.iter().map(|r| &r.metrics.teams[slot]);
        let sum = |f: &dyn Fn(&crate::metrics::TeamMetrics) -> u32| teams.clone().map(f).sum::<u32>();
        let (shots, hits, heads) = (sum(&|t| t.shots), sum(&|t| t.hits), sum(&|t| t.headshots));
        let (k, d) = (sum(&|t| t.kills), sum(&|t| t.deaths));
        let ratio = |a: u32, b: u32| (b > 0).then(|| a as f32 / b as f32);
        let ttk: Vec<f32> = teams.clone().flat_map(|t| t.time_to_kill.iter().copied()).collect();
        // Kills whose first hit (since full health) was the killing one.
        let one_bolt = ttk.iter().filter(|&&s| s <= 1e-4).count();
        let reactions: Vec<f32> = teams.clone().flat_map(|t| t.reactions.iter().copied()).collect();
        out.push_str(&format!(
            "| {} | {} | {:.1} | {:.2} | {} |",
            side(slot),
            reports[0].teams.get(slot).map_or("?", |t| t.difficulty.as_str()),
            k as f32 / n,
            k as f32 / d.max(1) as f32,
            pct(ratio(hits, shots)),
        ));
        for b in 0..BAND_NAMES.len() {
            let (s, h) = (sum(&|t| t.bands[b].shots), sum(&|t| t.bands[b].hits));
            out.push_str(&format!(" {} |", pct(ratio(h, s))));
        }
        out.push_str(&format!(
            " {} | {} | {} | {} | {} |",
            pct(ratio(heads, hits)),
            median(&ttk).map_or("-".into(), |m| format!("{m:.2} s")),
            pct((!ttk.is_empty()).then(|| one_bolt as f32 / ttk.len() as f32)),
            median(&reactions).map_or("-".into(), |m| format!("{m:.2} s")),
            pct(ratio(sum(&|t| t.stopped_shots), shots)),
        ));
        for b in 0..BAND_NAMES.len() {
            let (s, st) = (sum(&|t| t.bands[b].shots), sum(&|t| t.stopped_bands[b]));
            out.push_str(&format!(" {} |", pct(ratio(st, s))));
        }
        out.push('\n');
    }
    let loss = ticket_loss_per_minute(reports);
    let alive: Vec<[f32; 2]> = reports.iter().map(|r| r.metrics.mean_alive()).collect();
    let mean_alive = |slot: usize| alive.iter().map(|a| a[slot]).sum::<f32>() / n;
    out.push_str(&format!(
        "\nticket loss per minute: {} {}, {} {}; alive on the field (mean): {} {:.1}, {} {:.1}; alive-on-field \
         ratio {} : {} {}\n",
        side(0),
        loss[0].map_or("-".into(), |v| format!("{v:.2}")),
        side(1),
        loss[1].map_or("-".into(), |v| format!("{v:.2}")),
        side(0),
        mean_alive(0),
        side(1),
        mean_alive(1),
        side(1),
        side(0),
        alive_ratio(reports).map_or("-".into(), |v| format!("{v:.2}")),
    ));
    out.push_str(&class_table(reports));
    // S3, one owner each (`metrics/{support,arms,orders}.rs`).
    out.push_str(&crate::metrics::support::summary(reports));
    out.push_str(&crate::metrics::arms::summary(reports));
    out.push_str(&crate::metrics::orders::summary(reports));
    out
}

/// The R1 reaction metrics of a run ([`crate::react`]): the victims of a
/// first non-lethal hit (all, the surprised and those already in a duel),
/// their allies, and the behaviour counters, per the gates of
/// `docs/design/reactive-bots.md` section 4.2.
pub fn reactions(title: &str, reports: &[MatchReport]) -> String {
    reactions_for(title, reports, None)
}

/// [`reactions`] for the victims of one team slot (0 or 1; `None`: every
/// team): its hit episodes and its allies' episodes. The counters that are
/// not kept per team (G9 to G13, threat levels, callouts, cost) stay those
/// of every bot.
pub fn reactions_for(title: &str, reports: &[MatchReport], victim_slot: Option<u8>) -> String {
    use crate::react::{AllyEpisode, HitEpisode, Reactions};
    let keep_team = |t: u8| victim_slot.is_none_or(|v| v == t);
    let side = |slot: u8| {
        reports
            .first()
            .and_then(|r| r.teams.get(usize::from(slot)))
            .map_or(format!("team {}", slot + 1), |t| t.side.clone())
    };
    let who = victim_slot.map_or(String::new(), |v| format!(", {} victims", side(v)));
    let mut out = format!("#### {title}: reactions{who}\n\n");
    let hits: Vec<&HitEpisode> =
        reports.iter().flat_map(|r| r.metrics.react.hits.iter()).filter(|e| keep_team(e.team)).collect();
    if hits.is_empty() {
        out.push_str("no hit episodes\n");
        return out;
    }
    let secs = |v: Option<f32>| v.map_or("-".into(), |x| format!("{x:.2} s"));
    let share =
        |k: usize, n: usize| if n == 0 { "-".to_string() } else { format!("{:.0}%", 100.0 * k as f32 / n as f32) };
    out.push_str(
        "| victims | n | G1 first move (median) | moving within 0.6 s | G2 moved in 1 s (median) | G3 hidden or in \
         cover by 2 s | at its cover spot by 2 s | G4 exposed in 3 s (median) | G5 alive at 3 s | G6 fire back \
         within 3 s | fire back (median) | reached cover | first shot after cover (median) | G1 change of motion \
         (median) | changed within 0.6 s |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|\n",
    );
    type HitFilter = Box<dyn Fn(&HitEpisode) -> bool>;
    let groups: [(&str, HitFilter); 3] = [
        ("every", Box::new(|_| true)),
        ("shooter unknown at hit", Box::new(|e| !e.known)),
        ("shooter known at hit", Box::new(|e| e.known)),
    ];
    for (name, keep) in &groups {
        let g: Vec<&HitEpisode> = hits.iter().copied().filter(|e| keep(e)).collect();
        let n = g.len();
        let first: Vec<f32> = g.iter().map(|e| e.first_move.unwrap_or(f32::INFINITY)).collect();
        let shift: Vec<f32> = g.iter().map(|e| e.first_shift.unwrap_or(f32::INFINITY)).collect();
        let fire: Vec<f32> = g.iter().filter_map(|e| e.fire_back.filter(|t| *t <= 3.0)).collect();
        let gap: Vec<f32> = g.iter().filter_map(|e| Some(e.shot_after_arrive? - e.arrive?)).collect();
        let moved: Vec<f32> = g.iter().map(|e| e.moved_1s).collect();
        let exposed: Vec<f32> = g.iter().map(|e| e.exposed_3s).collect();
        out.push_str(&format!(
            "| {name} | {n} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
            secs(median(&first).filter(|m| m.is_finite())),
            share(first.iter().filter(|&&t| t <= 0.6).count(), n),
            median(&moved).map_or("-".into(), |m| format!("{m:.2} m")),
            share(g.iter().filter(|e| e.covered_2s).count(), n),
            share(g.iter().filter(|e| e.at_cover_2s).count(), n),
            secs(median(&exposed)),
            share(g.iter().filter(|e| e.alive_3s).count(), n),
            share(fire.len(), n),
            secs(median(&fire)),
            share(g.iter().filter(|e| e.arrive.is_some()).count(), n),
            secs(median(&gap)),
            secs(median(&shift).filter(|m| m.is_finite())),
            share(shift.iter().filter(|&&t| t <= 0.6).count(), n),
        ));
    }
    let allies: Vec<&AllyEpisode> =
        reports.iter().flat_map(|r| r.metrics.react.allies.iter()).filter(|a| keep_team(a.team)).collect();
    out.push_str(
        "\n| allies within 30 m | n | G7 response: faced and acted (median) | within 1.5 s | faced within 45 deg in \
         2 s | faced within 30 deg in 2 s | acted in 2 s | alert in 2 s | G8 fired at the attacker in 3 s \
         |\n|---|---|---|---|---|---|---|---|---|\n",
    );
    type AllyFilter = Box<dyn Fn(&AllyEpisode) -> bool>;
    let agroups: [(&str, AllyFilter); 5] = [
        ("every", Box::new(|_| true)),
        ("not yet fighting or in cover (G7)", Box::new(|a| !a.busy)),
        ("squad mates", Box::new(|a| a.mate)),
        ("with a line to the attacker", Box::new(|a| a.los)),
        ("without a line", Box::new(|a| !a.los)),
    ];
    for (name, keep) in &agroups {
        let g: Vec<&AllyEpisode> = allies.iter().copied().filter(|a| keep(a)).collect();
        let n = g.len();
        let resp: Vec<f32> = g.iter().map(|a| a.response().unwrap_or(f32::INFINITY)).collect();
        let within = |v: Option<f32>, t: f32| v.is_some_and(|x| x <= t);
        out.push_str(&format!(
            "| {name} | {n} | {} | {} | {} | {} | {} | {} | {} |\n",
            secs(median(&resp).filter(|m| m.is_finite())),
            share(resp.iter().filter(|&&r| r <= 1.5).count(), n),
            share(g.iter().filter(|a| within(a.turn45, 2.0)).count(), n),
            share(g.iter().filter(|a| within(a.turn30, 2.0)).count(), n),
            share(g.iter().filter(|a| within(a.act, 2.0)).count(), n),
            share(g.iter().filter(|a| within(a.alert, 2.0)).count(), n),
            share(g.iter().filter(|a| a.fire.is_some()).count(), n),
        ));
    }
    // G9: per hit, the squad mates' response times.
    let (mut spreads, mut pairs, mut same) = (Vec::new(), 0usize, 0usize);
    for r in reports {
        let mut by: std::collections::BTreeMap<u32, Vec<&AllyEpisode>> = Default::default();
        for a in r.metrics.react.allies.iter().filter(|a| a.mate && !a.busy && keep_team(a.team)) {
            by.entry(a.event).or_default().push(a);
        }
        for g in by.values() {
            let ts: Vec<f32> = g.iter().filter_map(|a| a.response()).collect();
            if ts.len() >= 2 {
                let mean = ts.iter().sum::<f32>() / ts.len() as f32;
                spreads.push((ts.iter().map(|t| (t - mean).powi(2)).sum::<f32>() / ts.len() as f32).sqrt());
            }
            let ticks: Vec<u64> = g.iter().filter_map(|a| a.alert_tick).collect();
            for i in 0..ticks.len() {
                for j in i + 1..ticks.len() {
                    pairs += 1;
                    same += usize::from(ticks[i] == ticks[j]);
                }
            }
        }
    }
    let sum = |f: &dyn Fn(&Reactions) -> u32| reports.iter().map(|r| f(&r.metrics.react)).sum::<u32>() as usize;
    let minutes = reports.iter().map(|r| r.metrics.react.bot_seconds).sum::<f32>() / 60.0;
    let samples = reports.iter().map(|r| r.metrics.behaviour.samples).sum::<u32>() as usize;
    let bsum = |f: &dyn Fn(&crate::metrics::Behaviour) -> u32| {
        reports.iter().map(|r| f(&r.metrics.behaviour)).sum::<u32>() as usize
    };
    let levels: [usize; 4] = std::array::from_fn(|k| sum(&|x| x.level_ticks[k]));
    let level_total = levels.iter().sum::<usize>();
    let ai_p99: Vec<f32> = reports.iter().map(|r| r.metrics.ai_ms_p99 as f32).collect();
    let step_p99: Vec<f32> = reports.iter().map(|r| r.metrics.step_ms_p99 as f32).collect();
    let ms = |v: Option<f32>| v.map_or("-".into(), |x| format!("{x:.2} ms"));
    out.push_str(&format!(
        "\n- G9 squad response spread (median sd): {}; same-tick pairs {} of {pairs}\n\
         - G10 moving to cover with a target, standing still: {} of {} ticks\n\
         - G11 frozen cover episodes: {} of {}\n\
         - G12 cover switches per bot-minute: {:.2}\n\
         - G13 investigate share {}; react share {}; eyes-on share {}; flank share {}\n\
         - reaction-goal entries per bot-minute {:.2}, take-cover entries {:.2}; left cover then re-hit by the same \
         attacker within 10 s: {} of {}\n\
         - threat levels (calm / alert / danger / pinned): {} / {} / {} / {}; sprinting near posts {}\n\
         - AI cost p99 per tick (median over matches) {}; step p99 {}\n",
        secs(median(&spreads)),
        share(same, pairs),
        share(sum(&|x| x.displace_still), sum(&|x| x.displace_ticks)),
        sum(&|x| x.displace_ticks),
        share(sum(&|x| x.frozen), sum(&|x| x.cover_episodes)),
        sum(&|x| x.cover_episodes),
        sum(&|x| x.cover_switches) as f32 / minutes.max(1e-3),
        share(bsum(&|b| b.investigate), samples),
        share(bsum(&|b| b.react), samples),
        share(bsum(&|b| b.eyes_on), samples),
        share(bsum(&|b| b.flank), samples),
        sum(&|x| x.react_entries) as f32 / minutes.max(1e-3),
        sum(&|x| x.cover_entries) as f32 / minutes.max(1e-3),
        share(sum(&|x| x.rehits), sum(&|x| x.cover_leaves)),
        sum(&|x| x.cover_leaves),
        share(levels[0], level_total),
        share(levels[1], level_total),
        share(levels[2], level_total),
        share(levels[3], level_total),
        share(sum(&|x| x.post_sprint), sum(&|x| x.post_ticks)),
        ms(median(&ai_p99)),
        ms(median(&step_p99)),
    ));
    let mut calls: std::collections::BTreeMap<String, u32> = Default::default();
    let mut cues: std::collections::BTreeMap<String, Vec<f32>> = Default::default();
    for r in reports {
        for (k, v) in &r.metrics.react.callouts {
            *calls.entry(k.clone()).or_default() += v;
        }
        for (k, v) in &r.metrics.react.cue_errors {
            cues.entry(k.clone()).or_default().extend(v);
        }
    }
    let match_minutes = reports.iter().map(|r| r.duration_s).sum::<f32>() / 60.0;
    if !calls.is_empty() {
        let list: Vec<String> =
            calls.iter().map(|(k, v)| format!("{k} {:.1}", *v as f32 / match_minutes.max(1e-3))).collect();
        out.push_str(&format!(
            "- callouts per match minute: {}; the same line within 30 m and 4 s: {}\n",
            list.join(", "),
            sum(&|x| x.callout_repeats)
        ));
    }
    if !cues.is_empty() {
        let list: Vec<String> =
            cues.iter().map(|(k, v)| format!("{k} {:.0} deg (n {})", median(v).unwrap_or(0.0), v.len())).collect();
        out.push_str(&format!("- direction cue error against the true attacker (median): {}\n", list.join(", ")));
    }
    out
}

/// The gunplay bench ([`battle_sim::gunplay`]) for every class: per rifle
/// and range, the hit chance on a torso by shot number for each case.
pub fn gunplay(classes: &[ClassSpec], ranges: &[f32], shots: u32, bursts: u32, seed: u64) -> String {
    let mut out = format!(
        "Hit chance on a {:.2} m torso circle by shot number, {bursts} bursts of {shots} per case, recoil \
         pulled down perfectly unless 'no pull'; 'released' and 'counter-strafed' fire {:.2} s after letting \
         go or tapping the other key from a full strafe.\n\n",
        TORSO_RADIUS, REACT_SECONDS
    );
    for class in classes {
        let w = &class.weapon;
        out.push_str(&format!(
            "## {} ({}, {:.1} shots/s, {:.0} damage, head x{:.2}, limbs x{:.2})\n\n",
            w.name, class.class, w.rounds_per_second, class.damage.base, class.damage.head, class.damage.limb
        ));
        for &range in ranges {
            out.push_str(&format!("### {range:.0} m\n\n| case | speed at shot 1 | cone 1 / {shots} |"));
            for i in 1..=shots {
                out.push_str(&format!(" {i} |"));
            }
            out.push_str(" mean |\n");
            out.push_str(&"|---".repeat(shots as usize + 4));
            out.push_str("|\n");
            for case in CASES {
                let r = bench(class, case, range, shots, bursts, seed);
                out.push_str(&format!(
                    "| {} | {:.0}% | {:.2} / {:.2} deg |",
                    case.name,
                    r.first_speed_frac * 100.0,
                    r.first_cone,
                    r.last_cone
                ));
                for h in &r.by_shot {
                    out.push_str(&format!(" {:.0} |", h * 100.0));
                }
                out.push_str(&format!(" {:.0} |\n", r.mean() * 100.0));
            }
            out.push('\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TeamReport;

    #[test]
    fn a_summary_names_the_sides_and_counts_wins() {
        let mut r = MatchReport { winner: "team 2".into(), duration_s: 300.0, ..Default::default() };
        r.teams = vec![
            TeamReport { side: "imp".into(), difficulty: "normal".into(), ..Default::default() },
            TeamReport { side: "all".into(), difficulty: "normal".into(), ..Default::default() },
        ];
        r.metrics.teams[0].kills = 50;
        r.metrics.teams[0].shots = 200;
        r.metrics.teams[0].hits = 40;
        r.metrics.teams[0].stopped_shots = 100;
        r.metrics.teams[0].time_to_kill = vec![0.0, 0.5, 1.0, 0.0];
        r.metrics.captures = 3;
        let s = summary("normal", &[r]);
        assert!(s.contains("| 50.0% | - | 50.0% |"), "half the kills by one bolt: {s}");
        assert!(s.contains("captures 3.0 per match (0.60 per minute)"), "{s}");
        assert!(s.contains("wins imp 0%, all 100%"), "{s}");
        assert!(s.contains("median match 5.0 min") && s.contains("10.0 kills per minute"), "{s}");
        assert!(s.contains("| imp | normal | 50.0 |") && s.contains("| 20.0% |") && s.contains("| 50.0% |"), "{s}");
    }
}
