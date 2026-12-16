use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use ryorin_hardcore_solver::engine::constants::{HeuristicConfig, DEFAULT_HEURISTIC};
use ryorin_hardcore_solver::engine::heuristic::evaluate_heuristic_with;
use ryorin_hardcore_solver::engine::probability::{
    deduce_known_slots, get_physical_slot0_live_prob,
};
use ryorin_hardcore_solver::engine::solver::{solve_with_heuristic, ExactMemo};
use ryorin_hardcore_solver::engine::types::{
    ActionKind, GameState, ItemCounts, ItemKey, ShootTarget, SlotKnowledge, TurnOwner, MAX_SHELLS,
    NUM_ITEMS,
};

#[derive(Clone, Copy)]
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_add(0x9E37_79B9_7F4A_7C15))
    }

    #[inline]
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    #[inline]
    fn range_usize(&mut self, lo: usize, hi_inclusive: usize) -> usize {
        if hi_inclusive <= lo {
            return lo;
        }
        let span = (hi_inclusive - lo + 1) as u64;
        lo + (self.next_u64() % span) as usize
    }

    #[inline]
    fn coin(&mut self) -> bool {
        (self.next_u64() & 1) == 1
    }

    fn shuffle<T>(&mut self, slice: &mut [T]) {
        for i in (1..slice.len()).rev() {
            let j = self.range_usize(0, i);
            slice.swap(i, j);
        }
    }
}

#[derive(Clone)]
struct FairBelief {
    orig_live: u8,
    orig_blank: u8,
    known: Vec<u8>,
    slot0_inverted: bool,
}

impl FairBelief {
    fn on_load(num_live: u8, num_blank: u8) -> Self {
        Self {
            orig_live: num_live,
            orig_blank: num_blank,
            known: vec![0u8; (num_live + num_blank) as usize],
            slot0_inverted: false,
        }
    }

    fn on_eject(&mut self, actual_is_live: bool) {
        let orig_was_live = if self.slot0_inverted {
            !actual_is_live
        } else {
            actual_is_live
        };
        if orig_was_live {
            self.orig_live = self.orig_live.saturating_sub(1);
        } else {
            self.orig_blank = self.orig_blank.saturating_sub(1);
        }
        if !self.known.is_empty() {
            self.known.remove(0);
        }
        self.slot0_inverted = false;
    }

    fn on_inverter(&mut self) {
        if !self.known.is_empty() && self.known[0] != 0 {
            if self.slot0_inverted {
                self.slot0_inverted = false;
            } else if self.known[0] == 1 {
                self.known[0] = 2;
                self.orig_live = self.orig_live.saturating_sub(1);
                self.orig_blank = self.orig_blank.saturating_add(1);
            } else {
                self.known[0] = 1;
                self.orig_blank = self.orig_blank.saturating_sub(1);
                self.orig_live = self.orig_live.saturating_add(1);
            }
        } else {
            self.slot0_inverted = !self.slot0_inverted;
        }
    }

    fn on_mag_reveal(&mut self, actual_is_live: bool) {
        if self.slot0_inverted {
            self.slot0_inverted = false;
            if actual_is_live {
                self.orig_blank = self.orig_blank.saturating_sub(1);
                self.orig_live = self.orig_live.saturating_add(1);
            } else {
                self.orig_live = self.orig_live.saturating_sub(1);
                self.orig_blank = self.orig_blank.saturating_add(1);
            }
        }
        if !self.known.is_empty() {
            self.known[0] = if actual_is_live { 1 } else { 2 };
        }
    }

    fn on_phone_reveal(&mut self, idx: usize, actual_is_live: bool) {
        if idx < self.known.len() {
            self.known[idx] = if actual_is_live { 1 } else { 2 };
        }
    }

    fn known_array(&self) -> [u8; MAX_SHELLS] {
        let mut out = [0u8; MAX_SHELLS];
        for (i, &v) in self.known.iter().take(MAX_SHELLS).enumerate() {
            out[i] = v;
        }
        out
    }
}

const ENDLESS_ITEM_CAPS: [u8; NUM_ITEMS] = [2, 2, 2, 1, 2, 2, 2, 2, 1];

#[derive(Clone)]
struct MatchEnv {
    max_hp: u8,
    dealer_hp: u8,
    player_hp: u8,
    dealer_items: ItemCounts,
    player_items: ItemCounts,
    dealer_cuff: u8,
    player_cuff: u8,
    is_sawed: bool,
    turn: TurnOwner,
    dealer_goes_first: bool,
    mag_index: usize,
    seq: Vec<bool>,
    dlr_belief: FairBelief,
    plr_belief: FairBelief,
}

impl MatchEnv {
    fn new(rng: &mut Rng, dealer_goes_first: bool) -> Self {
        let max_hp = rng.range_usize(2, 4) as u8;
        let mut env = Self {
            max_hp,
            dealer_hp: max_hp,
            player_hp: max_hp,
            dealer_items: ItemCounts::empty(),
            player_items: ItemCounts::empty(),
            dealer_cuff: 0,
            player_cuff: 0,
            is_sawed: false,
            turn: if dealer_goes_first {
                TurnOwner::Dealer
            } else {
                TurnOwner::Player
            },
            dealer_goes_first,
            mag_index: 0,
            seq: Vec::new(),
            dlr_belief: FairBelief::on_load(0, 0),
            plr_belief: FairBelief::on_load(0, 0),
        };
        env.start_magazine(rng);
        env
    }

    fn deal_items(items: &mut ItemCounts, count: usize, allow_saw: bool, rng: &mut Rng) {
        for _ in 0..count {
            if items.total() >= 8 {
                break;
            }
            let mut pool = [ItemKey::Mag; NUM_ITEMS];
            let mut len = 0usize;
            for k in ItemKey::ALL {
                if !allow_saw && k == ItemKey::Saw {
                    continue;
                }
                if items.get(k) < ENDLESS_ITEM_CAPS[k.index()] {
                    pool[len] = k;
                    len += 1;
                }
            }
            if len == 0 {
                break;
            }
            let pick = pool[rng.range_usize(0, len - 1)];
            items.inc(pick);
        }
    }

    fn start_magazine(&mut self, rng: &mut Rng) {
        self.dealer_cuff = 0;
        self.player_cuff = 0;
        self.is_sawed = false;
        self.turn = if self.dealer_goes_first {
            TurnOwner::Dealer
        } else {
            TurnOwner::Player
        };

        let items_to_grab = rng.range_usize(2, 5);
        let allow_saw = !(self.mag_index == 0 && self.max_hp == 2);
        Self::deal_items(&mut self.player_items, items_to_grab, allow_saw, rng);
        Self::deal_items(&mut self.dealer_items, items_to_grab, allow_saw, rng);

        let total_shells = rng.range_usize(2, 8);
        let live = (total_shells / 2).max(1);
        let blank = total_shells - live;

        self.seq.clear();
        for _ in 0..live {
            self.seq.push(true);
        }
        for _ in 0..blank {
            self.seq.push(false);
        }
        rng.shuffle(&mut self.seq);

        self.dlr_belief = FairBelief::on_load(live as u8, blank as u8);
        self.plr_belief = FairBelief::on_load(live as u8, blank as u8);
        self.mag_index += 1;
    }

    fn dealer_view(&self) -> GameState {
        let mut s = GameState {
            max_hp: self.max_hp,
            dealer_hp: self.dealer_hp,
            player_hp: self.player_hp,
            live: self.dlr_belief.orig_live,
            blank: self.dlr_belief.orig_blank,
            known: self.dlr_belief.known_array(),
            opp_slot0: SlotKnowledge::Unknown,
            is_inverted: self.dlr_belief.slot0_inverted,
            is_sawed: self.is_sawed,
            dealer_cuff: self.dealer_cuff,
            player_cuff: self.player_cuff,
            turn: TurnOwner::Dealer,
            dealer_goes_first: self.dealer_goes_first,
            dealer_items: self.dealer_items,
            player_items: self.player_items,
        };
        deduce_known_slots(&mut s);
        s
    }

    fn player_mirror_view(&self) -> GameState {
        let mut s = GameState {
            max_hp: self.max_hp,
            dealer_hp: self.player_hp,
            player_hp: self.dealer_hp,
            live: self.plr_belief.orig_live,
            blank: self.plr_belief.orig_blank,
            known: self.plr_belief.known_array(),
            opp_slot0: SlotKnowledge::Unknown,
            is_inverted: self.plr_belief.slot0_inverted,
            is_sawed: self.is_sawed,
            dealer_cuff: self.player_cuff,
            player_cuff: self.dealer_cuff,
            turn: TurnOwner::Dealer,
            dealer_goes_first: !self.dealer_goes_first,
            dealer_items: self.player_items,
            player_items: self.dealer_items,
        };
        deduce_known_slots(&mut s);
        s
    }

    fn reload_snapshot(&self) -> GameState {
        GameState {
            max_hp: self.max_hp,
            dealer_hp: self.dealer_hp,
            player_hp: self.player_hp,
            live: 0,
            blank: 0,
            known: [0; MAX_SHELLS],
            opp_slot0: SlotKnowledge::Unknown,
            is_inverted: false,
            is_sawed: false,
            dealer_cuff: 0,
            player_cuff: 0,
            turn: if self.dealer_goes_first {
                TurnOwner::Dealer
            } else {
                TurnOwner::Player
            },
            dealer_goes_first: self.dealer_goes_first,
            dealer_items: self.dealer_items,
            player_items: self.player_items,
        }
    }

    fn step(&mut self, action: ActionKind, rng: &mut Rng) {
        let actor = self.turn;
        match action {
            ActionKind::Shoot { target } => {
                let actual_live = self.seq.remove(0);
                let dmg = if self.is_sawed { 2 } else { 1 };
                self.is_sawed = false;
                self.dlr_belief.on_eject(actual_live);
                self.plr_belief.on_eject(actual_live);

                let victim = match target {
                    ShootTarget::Opponent => actor.opponent(),
                    ShootTarget::SelfTarget => actor,
                };
                if actual_live {
                    match victim {
                        TurnOwner::Dealer => self.dealer_hp = self.dealer_hp.saturating_sub(dmg),
                        TurnOwner::Player => self.player_hp = self.player_hp.saturating_sub(dmg),
                    }
                }
                if self.dealer_hp == 0 || self.player_hp == 0 || self.seq.is_empty() {
                    return;
                }
                let hit_self_blank = !actual_live && actor == victim;
                if !hit_self_blank {
                    match actor {
                        TurnOwner::Dealer => {
                            if self.dealer_cuff == 2 {
                                self.dealer_cuff = 0;
                            }
                            if self.player_cuff == 1 {
                                self.player_cuff = 2;
                                self.turn = TurnOwner::Dealer;
                            } else {
                                self.turn = TurnOwner::Player;
                            }
                        }
                        TurnOwner::Player => {
                            if self.player_cuff == 2 {
                                self.player_cuff = 0;
                            }
                            if self.dealer_cuff == 1 {
                                self.dealer_cuff = 2;
                                self.turn = TurnOwner::Player;
                            } else {
                                self.turn = TurnOwner::Dealer;
                            }
                        }
                    }
                }
            }
            ActionKind::Item { item } => {
                match actor {
                    TurnOwner::Dealer => self.dealer_items.dec(item),
                    TurnOwner::Player => self.player_items.dec(item),
                }
                self.apply_item(actor, item, rng);
            }
            ActionKind::Adrenaline { steal } => {
                match actor {
                    TurnOwner::Dealer => {
                        self.dealer_items.dec(ItemKey::Adrenaline);
                        self.player_items.dec(steal);
                    }
                    TurnOwner::Player => {
                        self.player_items.dec(ItemKey::Adrenaline);
                        self.dealer_items.dec(steal);
                    }
                }
                self.apply_item(actor, steal, rng);
            }
        }
    }

    fn apply_item(&mut self, actor: TurnOwner, item: ItemKey, rng: &mut Rng) {
        match item {
            ItemKey::Cig => match actor {
                TurnOwner::Dealer => self.dealer_hp = (self.dealer_hp + 1).min(self.max_hp),
                TurnOwner::Player => self.player_hp = (self.player_hp + 1).min(self.max_hp),
            },
            ItemKey::Saw => self.is_sawed = true,
            ItemKey::Cuff => match actor {
                TurnOwner::Dealer => self.player_cuff = 1,
                TurnOwner::Player => self.dealer_cuff = 1,
            },
            ItemKey::Beer => {
                let actual_live = self.seq.remove(0);
                self.dlr_belief.on_eject(actual_live);
                self.plr_belief.on_eject(actual_live);
                if self.seq.is_empty() {
                    self.is_sawed = false;
                }
            }
            ItemKey::Inv => {
                if !self.seq.is_empty() {
                    self.seq[0] = !self.seq[0];
                    self.dlr_belief.on_inverter();
                    self.plr_belief.on_inverter();
                }
            }
            ItemKey::Mag => {
                if !self.seq.is_empty() {
                    let actual_live = self.seq[0];
                    match actor {
                        TurnOwner::Dealer => self.dlr_belief.on_mag_reveal(actual_live),
                        TurnOwner::Player => self.plr_belief.on_mag_reveal(actual_live),
                    }
                }
            }
            ItemKey::Phone => {
                if self.seq.len() >= 2 {
                    let max_idx = (self.seq.len() - 1).min(7);
                    let idx = rng.range_usize(1, max_idx);
                    let actual_live = self.seq[idx];
                    match actor {
                        TurnOwner::Dealer => self.dlr_belief.on_phone_reveal(idx, actual_live),
                        TurnOwner::Player => self.plr_belief.on_phone_reveal(idx, actual_live),
                    }
                }
            }
            ItemKey::Med => {
                let heal = rng.coin();
                match actor {
                    TurnOwner::Dealer => {
                        if heal {
                            self.dealer_hp = (self.dealer_hp + 2).min(self.max_hp);
                        } else {
                            self.dealer_hp = self.dealer_hp.saturating_sub(1);
                        }
                    }
                    TurnOwner::Player => {
                        if heal {
                            self.player_hp = (self.player_hp + 2).min(self.max_hp);
                        } else {
                            self.player_hp = self.player_hp.saturating_sub(1);
                        }
                    }
                }
            }
            ItemKey::Adrenaline => {}
        }
    }
}

struct MatchOutcome {
    dealer_won: bool,
    reloads: Vec<GameState>,
    blind_saw_opps: usize,
    blind_saw_taken: usize,
}

fn play_match(
    seed: u64,
    dealer_goes_first: bool,
    dealer_heur: &HeuristicConfig,
    human_heur: &HeuristicConfig,
    budget: usize,
    record_reloads: bool,
) -> MatchOutcome {
    let mut deal_rng = Rng::new(seed ^ 0xA5A5_5A5A_1234_5678);
    let mut act_rng = Rng::new(seed ^ 0x5A5A_A5A5_8765_4321);
    let mut env = MatchEnv::new(&mut deal_rng, dealer_goes_first);
    let mut reloads = Vec::new();
    let mut blind_saw_opps = 0usize;
    let mut blind_saw_taken = 0usize;
    let mut steps = 0usize;

    while env.dealer_hp > 0 && env.player_hp > 0 && steps < 400 {
        if env.seq.is_empty() {
            if record_reloads {
                reloads.push(env.reload_snapshot());
            }
            env.start_magazine(&mut deal_rng);
            continue;
        }
        steps += 1;

        let action = match env.turn {
            TurnOwner::Dealer => {
                let view = env.dealer_view();
                let p_live = get_physical_slot0_live_prob(&view);
                let is_nonlethal_5050_saw_opp = !view.is_sawed
                    && view.dealer_items.get(ItemKey::Saw) > 0
                    && view.dealer_items.get(ItemKey::Mag) == 0
                    && view.player_hp >= 3
                    && (p_live - 0.5).abs() < 0.01;
                if is_nonlethal_5050_saw_opp {
                    blind_saw_opps += 1;
                }
                let mut memo = ExactMemo::default();
                let res = solve_with_heuristic(&view, budget, &mut memo, dealer_heur);
                let act = res
                    .ranked
                    .first()
                    .map(|r| r.action.kind)
                    .unwrap_or(ActionKind::Shoot {
                        target: ShootTarget::Opponent,
                    });
                if is_nonlethal_5050_saw_opp && act == (ActionKind::Item { item: ItemKey::Saw }) {
                    blind_saw_taken += 1;
                }
                act
            }
            TurnOwner::Player => {
                let mirror = env.player_mirror_view();
                let mut memo = ExactMemo::default();
                let res = solve_with_heuristic(&mirror, budget, &mut memo, human_heur);
                res.ranked
                    .first()
                    .map(|r| r.action.kind)
                    .unwrap_or(ActionKind::Shoot {
                        target: ShootTarget::Opponent,
                    })
            }
        };

        env.step(action, &mut act_rng);
    }

    MatchOutcome {
        dealer_won: env.player_hp == 0 && env.dealer_hp > 0,
        reloads,
        blind_saw_opps,
        blind_saw_taken,
    }
}

struct BatchRes {
    wins: Vec<bool>,
    blind_saw_opps: usize,
    blind_saw_taken: usize,
    reloads: Vec<(GameState, f64)>,
}

fn run_batch(
    seeds: &[u64],
    dealer_goes_first: bool,
    dealer_heur: &HeuristicConfig,
    human_heur: &HeuristicConfig,
    budget: usize,
    record_reloads: bool,
) -> BatchRes {
    let threads = std::thread::available_parallelism()
        .map(|p| p.get())
        .unwrap_or(4)
        .min(16);
    let next_idx = AtomicUsize::new(0);
    let next_ref = &next_idx;

    let mut per_thread: Vec<Vec<(usize, MatchOutcome)>> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(move || {
                    let mut local = Vec::new();
                    loop {
                        let i = next_ref.fetch_add(1, Ordering::Relaxed);
                        if i >= seeds.len() {
                            break;
                        }
                        let out = play_match(
                            seeds[i],
                            dealer_goes_first,
                            dealer_heur,
                            human_heur,
                            budget,
                            record_reloads,
                        );
                        local.push((i, out));
                    }
                    local
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });

    let mut wins = vec![false; seeds.len()];
    let mut blind_saw_opps = 0usize;
    let mut blind_saw_taken = 0usize;
    let mut reloads = Vec::new();
    for chunk in per_thread.drain(..) {
        for (i, out) in chunk {
            wins[i] = out.dealer_won;
            blind_saw_opps += out.blind_saw_opps;
            blind_saw_taken += out.blind_saw_taken;
            if record_reloads {
                let y = if out.dealer_won { 1.0 } else { 0.0 };
                for st in out.reloads {
                    reloads.push((st, y));
                }
            }
        }
    }
    BatchRes {
        wins,
        blind_saw_opps,
        blind_saw_taken,
        reloads,
    }
}

fn eval_brier_ll(samples: &[(GameState, f64)], cfg: &HeuristicConfig) -> (f64, f64) {
    let mut brier = 0.0;
    let mut ll = 0.0;
    for &(ref s, y) in samples {
        let p = evaluate_heuristic_with(s, cfg).clamp(1e-6, 1.0 - 1e-6);
        brier += (p - y).powi(2);
        ll += -(y * p.ln() + (1.0 - y) * (1.0 - p).ln());
    }
    let n = samples.len().max(1) as f64;
    (brier / n, ll / n)
}

fn reload_features(s: &GameState, item_hp_inv_scale: f64) -> [f64; 12] {
    let max_hp = s.max_hp.max(1) as f64;
    let item_scale = 1.0 + item_hp_inv_scale * (4.0 / max_hp - 1.0);
    let mut x = [0.0; 12];
    x[0] = (s.dealer_hp as f64 - s.player_hp as f64) / max_hp;
    x[1] = (if s.player_hp == 1 { 1.0 } else { 0.0 }) - (if s.dealer_hp == 1 { 1.0 } else { 0.0 });
    x[2] = (if s.dealer_goes_first { 1.0 } else { -1.0 }) / max_hp.sqrt();
    for k in ItemKey::ALL {
        let mut d_eff = s.dealer_items.get(k) as f64;
        let mut p_eff = s.player_items.get(k) as f64;
        if k == ItemKey::Cig {
            if s.dealer_hp >= s.max_hp {
                d_eff *= 0.55;
            }
            if s.player_hp >= s.max_hp {
                p_eff *= 0.55;
            }
        } else if k == ItemKey::Med {
            if s.dealer_hp <= 1 {
                d_eff *= 0.20;
            } else if s.dealer_hp >= s.max_hp {
                d_eff *= 0.35;
            }
            if s.player_hp <= 1 {
                p_eff *= 0.20;
            } else if s.player_hp >= s.max_hp {
                p_eff *= 0.35;
            }
        }
        x[3 + k.index()] = (d_eff - p_eff) * item_scale;
    }
    x
}

fn fit_logistic(samples: &[(GameState, f64)], item_hp_inv_scale: f64) -> HeuristicConfig {
    let mut w = [
        2.2, 0.25, 3.2, 0.20, 0.44, 0.10, 0.36, 0.30, 0.22, 0.20, 0.14, 0.10,
    ];
    let n = samples.len().max(1) as f64;
    let l2 = 2e-3;
    for step in 0..800 {
        let lr = 0.8 / (1.0 + 0.005 * step as f64);
        let mut grad = [0.0; 12];
        for &(ref s, y) in samples {
            let x = reload_features(s, item_hp_inv_scale);
            let mut dot = 0.0;
            for j in 0..12 {
                dot += w[j] * x[j];
            }
            let p = 1.0 / (1.0 + (-dot).exp());
            let err = p - y;
            for j in 0..12 {
                grad[j] += err * x[j];
            }
        }
        for j in 0..12 {
            let g = grad[j] / n + l2 * w[j];
            w[j] = (w[j] - lr * g).max(0.05);
        }
    }
    let mut cfg = DEFAULT_HEURISTIC;
    cfg.hp_diff_weight = w[0];
    cfg.one_hp_penalty = w[1];
    cfg.reload_first_mover_base = w[2];
    cfg.item_hp_inv_scale = item_hp_inv_scale;
    for k in 0..NUM_ITEMS {
        cfg.item_values[k] = w[3 + k];
    }
    cfg
}

fn report_row(name: &str, p_res: &BatchRes, d_res: &BatchRes, p_base: &BatchRes, d_base: &BatchRes) {
    let pw = p_res.wins.iter().filter(|&&b| b).count();
    let dw = d_res.wins.iter().filter(|&&b| b).count();
    let mut gained = 0usize;
    let mut lost = 0usize;
    for (res, base) in [(p_res, p_base), (d_res, d_base)] {
        for (&a, &b) in res.wins.iter().zip(base.wins.iter()) {
            if a && !b {
                gained += 1;
            } else if !a && b {
                lost += 1;
            }
        }
    }
    let diff = (gained as isize) - (lost as isize);
    let disc = (gained + lost) as f64;
    let z = if disc > 0.0 {
        (diff as f64) / disc.sqrt()
    } else {
        0.0
    };
    let opps = p_res.blind_saw_opps + d_res.blind_saw_opps;
    let taken = p_res.blind_saw_taken + d_res.blind_saw_taken;
    let saw_pct = if opps > 0 {
        100.0 * (taken as f64) / (opps as f64)
    } else {
        0.0
    };
    println!(
        "  {:<18} | PLR-1st={:5.2}% | DLR-1st={:5.2}% | Combined vs Current: {:+4} (+{}/-{}, z={:+.2}) | 50/50 blind-saw={:4.1}%",
        name,
        100.0 * pw as f64 / p_res.wins.len() as f64,
        100.0 * dw as f64 / d_res.wins.len() as f64,
        diff,
        gained,
        lost,
        z,
        saw_pct
    );
}

fn spot_check(name: &str, cfg: &HeuristicConfig) {
    // User's exact playtest spot 22:53:13: HP 4/4 vs 3/4, 2L 2B unknown, Dealer has Saw, Player has nothing
    let mut di = ItemCounts::empty();
    di.set(ItemKey::Saw, 1);
    for d_first in [false, true] {
        let s = GameState {
            max_hp: 4,
            dealer_hp: 4,
            player_hp: 3,
            live: 2,
            blank: 2,
            known: [0; MAX_SHELLS],
            opp_slot0: SlotKnowledge::Unknown,
            is_inverted: false,
            is_sawed: false,
            dealer_cuff: 0,
            player_cuff: 0,
            turn: TurnOwner::Dealer,
            dealer_goes_first: d_first,
            dealer_items: di,
            player_items: ItemCounts::empty(),
        };
        let mut memo = ExactMemo::default();
        let res = solve_with_heuristic(&s, 200_000, &mut memo, cfg);
        let top2: Vec<String> = res
            .ranked
            .iter()
            .take(2)
            .map(|r| format!("{}:{:.1}%", r.action.label, r.ev * 100.0))
            .collect();
        println!(
            "    [4v3 2L2B Saw | d_first={:<5}] {:<18} -> {}",
            d_first,
            name,
            top2.join(", ")
        );
    }
}

fn main() {
    let t0 = Instant::now();
    let budget = 15_000usize;

    // Candidate 1: OnlyReloadFix (fixes hp/1hp/first, keeps original item weights)
    let only_reload = HeuristicConfig {
        hp_diff_weight: 2.20,
        one_hp_penalty: 0.25,
        reload_first_mover_base: 3.30,
        item_hp_inv_scale: 0.5,
        ..DEFAULT_HEURISTIC
    };

    // Candidate 2: Reload + clean empirically informed item weights (keeps strong Mag/Adr for depth-0 leaves)
    let clean_calibrated = HeuristicConfig {
        hp_diff_weight: 2.20,
        one_hp_penalty: 0.25,
        reload_first_mover_base: 3.30,
        mid_round_turn_bonus: 0.25,
        full_hp_cig_factor: 0.55,
        one_hp_med_factor: 0.20,
        full_hp_med_factor: 0.35,
        sigmoid_k: 1.0,
        item_hp_inv_scale: 1.0,
        item_values: [
            0.22, // Mag
            0.44, // Saw
            0.10, // Beer
            0.36, // Cuff
            0.30, // Cig
            0.22, // Inv
            0.24, // Adrenaline
            0.14, // Med
            0.09, // Phone
        ],
    };

    // Round-2 bootstrapped self-play (2000 games) using clean_calibrated on BOTH sides to remove Phase-1 bias!
    println!("=== Bootstrapped Round-2 Reload Sampling (2000 matches with CleanCalibrated vs CleanCalibrated) ===");
    let boot_p = run_batch(&(300_000..301_000).collect::<Vec<_>>(), false, &clean_calibrated, &clean_calibrated, budget, true);
    let boot_d = run_batch(&(400_000..401_000).collect::<Vec<_>>(), true, &clean_calibrated, &clean_calibrated, budget, true);
    let mut boot_samples = boot_p.reloads;
    boot_samples.extend(boot_d.reloads);
    let boot_fit = fit_logistic(&boot_samples, 1.0);
    println!("Collected {} bootstrapped reload states in {:.1}s", boot_samples.len(), t0.elapsed().as_secs_f64());
    for (n, c) in [
        ("Current", &DEFAULT_HEURISTIC),
        ("OnlyReload", &only_reload),
        ("CleanCalibrated", &clean_calibrated),
        ("BootFit(1.0)", &boot_fit),
    ] {
        let (br, ll) = eval_brier_ll(&boot_samples, c);
        println!(
            "  {:<16} Brier={:.5} LL={:.5} | hp={:.2} 1hp={:.2} first={:.2} sc={:.1} | items[M={:.2} S={:.2} B={:.2} Cf={:.2} Cg={:.2} I={:.2} A={:.2} Md={:.2} P={:.2}]",
            n, br, ll, c.hp_diff_weight, c.one_hp_penalty, c.reload_first_mover_base, c.item_hp_inv_scale,
            c.item_values[0], c.item_values[1], c.item_values[2], c.item_values[3], c.item_values[4],
            c.item_values[5], c.item_values[6], c.item_values[7], c.item_values[8]
        );
    }

    // Out-of-sample 3000-seed ablation vs BOTH Current-Human and CleanCalibrated-Human (non-exploitation proof!)
    let seeds_p: Vec<u64> = (500_000..501_500).collect();
    let seeds_d: Vec<u64> = (600_000..601_500).collect();

    let cands: [(&str, &HeuristicConfig); 4] = [
        ("Current", &DEFAULT_HEURISTIC),
        ("OnlyReload", &only_reload),
        ("CleanCalibrated", &clean_calibrated),
        ("BootFit(1.0)", &boot_fit),
    ];

    for (opp_name, opp_cfg) in [
        ("Current-Human (3000 paired seeds)", &DEFAULT_HEURISTIC),
        ("Calibrated-Human (3000 paired seeds)", &clean_calibrated),
    ] {
        println!("\n=== Ablation vs {opp_name} ===");
        let mut rows = Vec::new();
        for &(name, cfg) in &cands {
            let pr = run_batch(&seeds_p, false, cfg, opp_cfg, budget, false);
            let dr = run_batch(&seeds_d, true, cfg, opp_cfg, budget, false);
            rows.push((name, pr, dr));
        }
        let (_, ref p_base, ref d_base) = rows[0];
        for (name, pr, dr) in &rows {
            report_row(name, pr, dr, p_base, d_base);
        }
    }

    println!("\n=== Playtest Spot Check (4v3 HP, 2L 2B, Dealer has Saw) ===");
    for &(name, cfg) in &cands {
        spot_check(name, cfg);
    }

    println!("\nTotal ablation runtime: {:.2}s", t0.elapsed().as_secs_f64());
}
