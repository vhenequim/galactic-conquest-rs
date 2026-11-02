//! What the AI still has to do this half-turn, kept between calls of
//! [`crate::ai::next_action`].
//!
//! The original decides its purchase, its fleet build and its move in one
//! frame from one evaluation of the map (`ai: Enter`), then carries them out
//! over the next seconds. [`crate::ai::next_action`] returns one action per
//! call, so after the first action of a plan the rest has to survive until
//! the next call. [`GameState`] has no field for it and the AI may not add
//! one, so the rest of the plan is stored in the only free-form part of the
//! state: the RNG word.
//!
//! The word becomes a tag of three parts:
//!
//! * a 24-bit check: a hash of the payload and of the state the plan
//!   expects after the action just returned (everything but the RNG,
//!   [`fingerprint`]),
//! * a 24-bit payload: the planned fleet build and the move (or end of turn),
//! * 16 bits carried over from the RNG.
//!
//! On the next call the tag is accepted only if the check matches the state
//! as it is then, so the plan continues exactly when the front end applied
//! the action and nothing else changed, also across a save and load. Any
//! other state (a fresh half-turn, an edited state) fails the check (a false
//! match has probability `2^-24` and must still decode to a legal action)
//! and the AI plans afresh. When the plan's last action is returned, the RNG
//! is reseeded from the tag and the state, so play continues with a well
//! mixed generator.

use crate::rng::Rng;
use crate::rules::{Era, NodeId};
use crate::state::{BattleKind, Controller, GameState, MoveRecord, Phase, VictoryKind};

/// What is left of a half-turn plan after its first action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    /// The fleet to build next, if the plan builds one and has not yet.
    pub build: Option<NodeId>,
    /// The final action: a move, or the end of the turn.
    pub finish: Option<(NodeId, NodeId)>,
}

const CHECK_SHIFT: u32 = 40;
const PAYLOAD_SHIFT: u32 = 16;
const PAYLOAD_MASK: u64 = 0xff_ffff;
const CARRY_MASK: u64 = 0xffff;
const SALT: u64 = 0x6763_5f61_695f_706c; // "gc_ai_pl"

/// Payload bits: `[0]` always 1, `[1..7)` build planet index + 1 (0 = none),
/// `[7..17)` move origin node index + 1 (0 = end of turn), `[17..24)` lane
/// index from the origin.
const BUILD_BITS: u32 = 6;
const FROM_BITS: u32 = 10;
const TO_BITS: u32 = 7;

fn encode(era: &Era, pending: &Pending) -> Option<u64> {
    let build = match &pending.build {
        None => 0,
        Some(p) => era.planets.iter().position(|q| &q.id == p)? as u64 + 1,
    };
    let (from, to) = match &pending.finish {
        None => (0, 0),
        Some((from, to)) => {
            let fi = era.lanes.keys().position(|n| n == from)? as u64 + 1;
            let ti = era.neighbours(from).iter().position(|n| n == to)? as u64;
            (fi, ti)
        }
    };
    if build >= 1 << BUILD_BITS || from >= 1 << FROM_BITS || to >= 1 << TO_BITS {
        return None;
    }
    Some(1 | build << 1 | from << (1 + BUILD_BITS) | to << (1 + BUILD_BITS + FROM_BITS))
}

fn decode(era: &Era, payload: u64) -> Option<Pending> {
    if payload & 1 == 0 {
        return None;
    }
    let field = |shift: u32, bits: u32| ((payload >> shift) & ((1 << bits) - 1)) as usize;
    let build = field(1, BUILD_BITS);
    let from = field(1 + BUILD_BITS, FROM_BITS);
    let to = field(1 + BUILD_BITS + FROM_BITS, TO_BITS);
    let build = match build {
        0 => None,
        i => Some(era.planets.get(i - 1)?.id.clone()),
    };
    let finish = match from {
        0 => None,
        i => {
            let from = era.lanes.keys().nth(i - 1)?.clone();
            let to = era.neighbours(&from).get(to)?.clone();
            Some((from, to))
        }
    };
    Some(Pending { build, finish })
}

/// FNV-1a over a byte encoding of the values fed to it. The encoding is
/// this module's own (lengths before strings and lists), so the hash is
/// stable across builds and platforms.
struct Fnv(u64);

impl Fnv {
    fn bytes(&mut self, buf: &[u8]) {
        for &b in buf {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn u64(&mut self, v: u64) {
        self.bytes(&v.to_le_bytes());
    }

    fn str(&mut self, s: &str) {
        self.u64(s.len() as u64);
        self.bytes(s.as_bytes());
    }

    fn opt_str(&mut self, s: Option<&str>) {
        match s {
            None => self.u64(0),
            Some(s) => {
                self.u64(1);
                self.str(s);
            }
        }
    }

    fn strs<'a>(&mut self, items: impl ExactSizeIterator<Item = &'a String>) {
        self.u64(items.len() as u64);
        for s in items {
            self.str(s);
        }
    }

    fn move_record(&mut self, m: &MoveRecord) {
        self.u64(u64::from(m.team.number()));
        self.str(&m.from);
        self.str(&m.to);
        self.u64(u64::from(m.turn));
    }

    fn kind(&mut self, k: BattleKind) {
        self.u64(match k {
            BattleKind::Space => 0,
            BattleKind::Ground => 1,
        });
    }
}

/// A hash of everything in `state` except the RNG.
pub fn fingerprint(state: &GameState) -> u64 {
    // Destructured in full so that a new field cannot be forgotten here.
    let GameState {
        format,
        era,
        scenario,
        turn,
        active_team,
        credits,
        owners,
        fleets,
        units,
        researched,
        bonus_slots,
        active_bonus,
        recent_planets,
        launch_mission,
        victory,
        phase,
        controllers,
        rng: _,
    } = state;
    let mut h = Fnv(0xcbf2_9ce4_8422_2325);
    h.u64(u64::from(*format));
    h.str(era);
    h.str(scenario);
    h.u64(u64::from(*turn));
    h.u64(u64::from(active_team.number()));
    for &c in credits {
        h.u64(c as u64);
    }
    h.u64(owners.len() as u64);
    for (p, &o) in owners {
        h.str(p);
        h.u64(u64::from(u8::from(o)));
    }
    h.u64(fleets.len() as u64);
    for (p, &f) in fleets {
        h.str(p);
        h.u64(u64::from(u8::from(f)));
    }
    for set in units.iter().chain(researched) {
        h.strs(set.iter());
    }
    for slots in bonus_slots {
        h.u64(slots.len() as u64);
        for s in slots {
            h.opt_str(s.as_deref());
        }
    }
    for b in active_bonus {
        h.opt_str(b.as_deref());
    }
    h.strs(recent_planets.iter());
    h.opt_str(launch_mission.as_deref());
    match victory.kind {
        VictoryKind::Planets => h.u64(0),
        VictoryKind::BaseCapture => h.u64(1),
        VictoryKind::Turns(n) => {
            h.u64(2);
            h.u64(u64::from(n));
        }
        VictoryKind::Credits(n) => {
            h.u64(3);
            h.u64(n as u64);
        }
    }
    h.u64(victory.planet_limit.map_or(u64::MAX, u64::from));
    match phase {
        Phase::Command => h.u64(0),
        Phase::Moved { last_move } => {
            h.u64(1);
            h.move_record(last_move);
        }
        Phase::BattlePending { node, undo } => {
            h.u64(2);
            h.str(node);
            match undo {
                None => h.u64(0),
                Some(m) => {
                    h.u64(1);
                    h.move_record(m);
                }
            }
        }
        Phase::BonusCard { node, kind, mission, defending } => {
            h.u64(3);
            h.str(node);
            h.kind(*kind);
            h.str(mission);
            h.u64(u64::from(*defending));
        }
        Phase::Battle { node, kind, mission } => {
            h.u64(4);
            h.str(node);
            h.kind(*kind);
            h.str(mission);
        }
        Phase::Summary => h.u64(5),
        Phase::GameOver { winner } => {
            h.u64(6);
            h.u64(u64::from(winner.number()));
        }
    }
    for c in controllers {
        h.u64(match c {
            Controller::Human => 0,
            Controller::Ai => 1,
        });
    }
    h.0
}

/// The SplitMix64 output function: a bijective 64-bit mixer.
fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn check(fp: u64, payload: u64) -> u64 {
    mix(fp ^ mix(payload ^ SALT)) >> CHECK_SHIFT
}

/// The RNG word that stores `pending` for the state `expected` (the state
/// once the action being returned is applied), carrying the low 16 bits of
/// `carry`. `None` if the plan does not fit the payload (an era with more
/// than 63 planets, 1023 nodes or 127 lanes from one node).
pub fn remember(era: &Era, expected: &GameState, pending: &Pending, carry: u64) -> Option<Rng> {
    let payload = encode(era, pending)?;
    let fp = fingerprint(expected);
    Some(Rng::new(check(fp, payload) << CHECK_SHIFT | payload << PAYLOAD_SHIFT | (carry & CARRY_MASK)))
}

/// The pending plan stored in `state`'s RNG word, if its check matches.
pub fn recall(era: &Era, state: &GameState) -> Option<Pending> {
    let word = state.rng.state();
    let payload = (word >> PAYLOAD_SHIFT) & PAYLOAD_MASK;
    let fp = fingerprint(state);
    if word >> CHECK_SHIFT != check(fp, payload) {
        return None;
    }
    decode(era, payload)
}

/// The generator to continue with once the plan stored in `state`'s RNG
/// word is finished: seeded from the word and the state.
pub fn release(state: &GameState) -> Rng {
    let word = state.rng.state();
    let fp = fingerprint(state);
    Rng::new(mix(word ^ fp.rotate_left(32) ^ SALT))
}
