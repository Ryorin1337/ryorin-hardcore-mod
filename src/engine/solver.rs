use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rustc_hash::FxHashMap;

use super::constants::{HeuristicConfig, DEFAULT_HEURISTIC, DEFAULT_NODE_BUDGET};
use super::heuristic::evaluate_heuristic_with;
use super::probability::{
    actor_knows_slot0, deduce_known_slots, get_actor_perceived_slot0_live_prob,
    get_physical_slot0_live_prob, is_prob_stochastic, pop_slot0, resolve_mag_reveal, EPS,
};
use super::transition::{
    apply_inverter_effect, apply_shot, get_action_transitions, get_legal_actions, ActionBranch,
};
use super::types::{
    Action, ActionKind, GameState, ItemCounts, ItemKey, RankedAction, ShootTarget, SlotKnowledge,
    SolveResult, TerminalKind, TurnOwner, MAX_SHELLS,
};

const DEPTH_SCHEDULE: [u8; 10] = [1, 2, 3, 4, 5, 6, 8, 12, 24, 64];
const TIE_EPS: f64 = 1e-5;

/// Zero-heap bit-packed state key covering every Endless Mode dimension (collision-free).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StateKey {
    pub meta_and_known: u64,
    pub dealer_items: u64,
    pub player_items: u64,
}

#[inline]
fn pack_items(items: &ItemCounts) -> u64 {
    let a = &items.0;
    (a[0] as u64)
        | ((a[1] as u64) << 4)
        | ((a[2] as u64) << 8)
        | ((a[3] as u64) << 12)
        | ((a[4] as u64) << 16)
        | ((a[5] as u64) << 20)
        | ((a[6] as u64) << 24)
        | ((a[7] as u64) << 28)
        | ((a[8] as u64) << 32)
}

#[inline]
pub fn serialize_state(s: &GameState) -> StateKey {
    let o0 = match s.opp_slot0 {
        SlotKnowledge::Unknown => 0u64,
        SlotKnowledge::Live => 1u64,
        SlotKnowledge::Blank => 2u64,
    };

    let meta: u64 = (if s.turn == TurnOwner::Dealer { 0 } else { 1 })
        | ((s.max_hp as u64) << 1)
        | ((s.dealer_hp as u64) << 4)
        | ((s.player_hp as u64) << 7)
        | ((s.live as u64) << 10)
        | ((s.blank as u64) << 14)
        | (o0 << 18)
        | ((s.is_inverted as u64) << 20)
        | ((s.is_sawed as u64) << 21)
        | ((s.dealer_cuff as u64) << 22)
        | ((s.player_cuff as u64) << 24)
        | ((s.dealer_goes_first as u64) << 26);

    let total = s.total_shells().min(MAX_SHELLS);
    let mut known_bits = 0u64;
    let mut i = 0;
    while i < total {
        known_bits = (known_bits << 2) | (s.known[i] as u64);
        i += 1;
    }

    StateKey {
        meta_and_known: meta | (known_bits << 32),
        dealer_items: pack_items(&s.dealer_items),
        player_items: pack_items(&s.player_items),
    }
}

pub type ExactMemo = FxHashMap<StateKey, f64>;

/// Canonical ordering for commutative deterministic items used within the same turn
/// (eliminates k! redundant permutations with zero accuracy loss, symmetric for MAX and MIN turns).
#[inline]
fn det_commute_rank(kind: ActionKind) -> Option<u8> {
    match kind {
        ActionKind::Item { item: ItemKey::Cig } => Some(1),
        ActionKind::Adrenaline { steal: ItemKey::Cig } => Some(2),
        ActionKind::Item {
            item: ItemKey::Cuff,
        } => Some(3),
        ActionKind::Adrenaline {
            steal: ItemKey::Cuff,
        } => Some(4),
        ActionKind::Item { item: ItemKey::Saw } => Some(5),
        ActionKind::Adrenaline {
            steal: ItemKey::Saw,
        } => Some(6),
        // Inv changes slot-0 polarity (unlocking Cuff/Saw), so it is NOT commutative with them.
        _ => None,
    }
}

/// Normalize `min_det_rank` to 0 when no blocked deterministic item is actually available,
/// maximizing transposition table hit rate without sacrificing exactness.
#[inline]
fn normalize_det_rank(state: &GameState, min_det_rank: u8) -> u8 {
    if min_det_rank <= 1 {
        return 0;
    }
    let actor = state.turn;
    let ai = state.actor_items(actor);
    let oi = state.opponent_items(actor);
    let has_adr = ai.get(ItemKey::Adrenaline) > 0;
    let opp_cuff = state.opponent_cuff(actor);
    let total = state.total_shells();
    let p_perceived = get_actor_perceived_slot0_live_prob(state, actor);

    if min_det_rank > 1 && ai.get(ItemKey::Cig) > 0 {
        return min_det_rank;
    }
    if min_det_rank > 2 && has_adr && oi.get(ItemKey::Cig) > 0 {
        return min_det_rank;
    }
    if min_det_rank > 3 && ai.get(ItemKey::Cuff) > 0 && opp_cuff == 0 && total > 1 && p_perceived > EPS {
        return min_det_rank;
    }
    if min_det_rank > 4
        && has_adr
        && oi.get(ItemKey::Cuff) > 0
        && opp_cuff == 0
        && total > 1
        && (p_perceived > EPS || state.live == 0)
    {
        return min_det_rank;
    }
    if min_det_rank > 5 && ai.get(ItemKey::Saw) > 0 && !state.is_sawed {
        return min_det_rank;
    }
    0
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BoundKind {
    Exact,
    Lower,
    Upper,
}

#[derive(Clone, Copy)]
struct DepthSearchResult {
    ev: f64,
    /// True only if no leaf hit `depth == 0` heuristic and no action was skipped for shallow depth.
    exact: bool,
    budget_hit: bool,
    bound: BoundKind,
}

struct SearchContext<'a> {
    shared_exact: &'a ExactMemo,
    local_exact: ExactMemo,
    depth_memo: FxHashMap<(u8, u8, StateKey), (f64, bool, BoundKind)>,
    heur: &'a HeuristicConfig,
    node_budget: usize,
    deadline: Option<Instant>,
    stop_flag: Option<&'a AtomicBool>,
    used: usize,
}

impl<'a> SearchContext<'a> {
    #[inline]
    fn get_exact(&self, key: &StateKey) -> Option<f64> {
        self.local_exact
            .get(key)
            .copied()
            .or_else(|| self.shared_exact.get(key).copied())
    }

    #[inline]
    fn insert_exact(&mut self, key: StateKey, ev: f64) {
        self.local_exact.insert(key, ev);
    }

    #[inline]
    fn check_budget(&mut self) -> bool {
        if self.used >= self.node_budget {
            return true;
        }
        if (self.used & 1023) == 0 {
            if let Some(flag) = self.stop_flag {
                if flag.load(Ordering::Relaxed) {
                    return true;
                }
            }
            if let Some(dl) = self.deadline {
                if Instant::now() >= dl {
                    if let Some(flag) = self.stop_flag {
                        flag.store(true, Ordering::Relaxed);
                    }
                    return true;
                }
            }
        }
        false
    }
}

/// Depth-limited Adversarial Expectiminimax (`TurnOwner::Dealer` = MAX, `TurnOwner::Player` = MIN):
/// - Values are Dealer win probability in `[0.0, 1.0]`.
/// - Two-sided Alpha-Beta on deterministic transitions (`branches.len() == 1`).
/// - One-sided exact Star1 pruning on chance transitions (`branches.len() >= 2`):
///   MAX uses `[child_alpha, 1.0]` (never mixes Lower/Upper), MIN uses `[0.0, child_beta]`.
/// - Zero cache pollution: only `min_det_rank == 0 && exact && bound == Exact` enters `exact_memo`.
fn search_depth(
    state: &GameState,
    depth: u8,
    alpha: f64,
    beta: f64,
    min_det_rank: u8,
    allow_quiesce: bool,
    ctx: &mut SearchContext<'_>,
) -> DepthSearchResult {
    if state.player_hp == 0 {
        return DepthSearchResult {
            ev: 1.0,
            exact: true,
            budget_hit: false,
            bound: BoundKind::Exact,
        };
    }
    if state.dealer_hp == 0 {
        return DepthSearchResult {
            ev: 0.0,
            exact: true,
            budget_hit: false,
            bound: BoundKind::Exact,
        };
    }
    if state.total_shells() == 0 {
        return DepthSearchResult {
            ev: evaluate_heuristic_with(state, ctx.heur),
            exact: true,
            budget_hit: false,
            bound: BoundKind::Exact,
        };
    }

    if depth == 0 {
        if ctx.check_budget() {
            return DepthSearchResult {
                ev: 0.0,
                exact: false,
                budget_hit: true,
                bound: BoundKind::Exact,
            };
        }
        ctx.used += 1;
        let actor = state.turn;
        let ev = if allow_quiesce
            && (state.is_sawed || state.is_inverted || actor_knows_slot0(state, actor))
        {
            match quiesce_eval(state, 3, ctx) {
                Some(v) => v,
                None => {
                    return DepthSearchResult {
                        ev: 0.0,
                        exact: false,
                        budget_hit: true,
                        bound: BoundKind::Exact,
                    };
                }
            }
        } else {
            evaluate_heuristic_with(state, ctx.heur)
        };
        return DepthSearchResult {
            ev,
            exact: false,
            budget_hit: false,
            bound: BoundKind::Exact,
        };
    }

    let min_det_rank = normalize_det_rank(state, min_det_rank);
    let key = serialize_state(state);

    // Exact cache hit is valid for any min_det_rank & window
    if let Some(cached) = ctx.get_exact(&key) {
        return DepthSearchResult {
            ev: cached,
            exact: true,
            budget_hit: false,
            bound: BoundKind::Exact,
        };
    }

    if let Some(&(cached, was_exact, bnd)) = ctx.depth_memo.get(&(depth, min_det_rank, key)) {
        match bnd {
            BoundKind::Exact => {
                return DepthSearchResult {
                    ev: cached,
                    exact: was_exact,
                    budget_hit: false,
                    bound: BoundKind::Exact,
                };
            }
            BoundKind::Upper if cached <= alpha + EPS => {
                return DepthSearchResult {
                    ev: cached,
                    exact: was_exact,
                    budget_hit: false,
                    bound: BoundKind::Upper,
                };
            }
            BoundKind::Lower if cached >= beta - EPS => {
                return DepthSearchResult {
                    ev: cached,
                    exact: was_exact,
                    budget_hit: false,
                    bound: BoundKind::Lower,
                };
            }
            _ => {}
        }
    }

    if ctx.check_budget() {
        return DepthSearchResult {
            ev: 0.0,
            exact: false,
            budget_hit: true,
            bound: BoundKind::Exact,
        };
    }
    ctx.used += 1;

    let actions = get_legal_actions(state);
    if actions.is_empty() {
        return DepthSearchResult {
            ev: evaluate_heuristic_with(state, ctx.heur),
            exact: true,
            budget_hit: false,
            bound: BoundKind::Exact,
        };
    }

    let is_max = state.turn == TurnOwner::Dealer;

    if is_max {
        let mut best_ev = -1.0_f64;
        let mut max_upper = -1.0_f64;
        let mut cur_alpha = alpha;
        let mut best_exact = false;
        let mut all_actions_exact = true;
        let mut skipped_shallow_phone = false;

        for action in &actions {
            let next_det_rank = if let Some(rank) = det_commute_rank(action.kind) {
                if rank < min_det_rank {
                    continue;
                }
                rank
            } else {
                0
            };

            if depth <= 2
                && matches!(
                    action.kind,
                    ActionKind::Item {
                        item: ItemKey::Phone
                    } | ActionKind::Adrenaline {
                        steal: ItemKey::Phone
                    }
                )
            {
                skipped_shallow_phone = true;
                continue;
            }

            let branches = get_action_transitions(state, action);
            let child_allow_quiesce = !matches!(action.kind, ActionKind::Shoot { .. });

            let (action_ev, action_exact, action_bound) = if branches.len() == 1 {
                let res = search_depth(
                    &branches[0].next_state,
                    depth - 1,
                    cur_alpha,
                    beta,
                    next_det_rank,
                    child_allow_quiesce,
                    ctx,
                );
                if res.budget_hit {
                    return DepthSearchResult {
                        ev: 0.0,
                        exact: false,
                        budget_hit: true,
                        bound: BoundKind::Exact,
                    };
                }
                (res.ev, res.exact, res.bound)
            } else {
                let use_star1 = depth >= 3;
                let mut ev = 0.0;
                let mut rem_prob = 1.0;
                let mut act_exact = true;
                let mut any_upper = false;

                for b in &branches {
                    rem_prob = (rem_prob - b.prob).max(0.0);
                    let child_alpha = if use_star1 && cur_alpha > EPS && b.prob > EPS {
                        ((cur_alpha - ev - rem_prob) / b.prob).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    // One-sided Star1 [child_alpha, 1.0] guarantees children never return Lower
                    let res = search_depth(
                        &b.next_state,
                        depth - 1,
                        child_alpha,
                        1.0,
                        next_det_rank,
                        child_allow_quiesce,
                        ctx,
                    );
                    if res.budget_hit {
                        return DepthSearchResult {
                            ev: 0.0,
                            exact: false,
                            budget_hit: true,
                            bound: BoundKind::Exact,
                        };
                    }
                    ev += b.prob * res.ev;
                    if !res.exact {
                        act_exact = false;
                    }
                    if res.bound == BoundKind::Upper {
                        any_upper = true;
                    }

                    if use_star1 && rem_prob > EPS && cur_alpha > EPS && ev + rem_prob <= cur_alpha + EPS {
                        ev = (ev + rem_prob).min(1.0);
                        any_upper = true;
                        break;
                    }
                }
                let bnd = if any_upper {
                    BoundKind::Upper
                } else {
                    BoundKind::Exact
                };
                (ev, act_exact, bnd)
            };

            if !action_exact {
                all_actions_exact = false;
            }

            if action_bound == BoundKind::Upper {
                if action_ev > max_upper {
                    max_upper = action_ev;
                }
                continue;
            }

            if action_ev > best_ev {
                best_ev = action_ev;
                best_exact = action_exact;
                if best_ev > cur_alpha {
                    cur_alpha = best_ev;
                }
            } else if (action_ev - best_ev).abs() <= EPS && action_exact {
                best_exact = true;
            }

            // Exact 1.0 win short-circuit (valid regardless of min_det_rank!)
            if best_ev >= 1.0 - EPS && best_exact {
                ctx.insert_exact(key, 1.0);
                return DepthSearchResult {
                    ev: 1.0,
                    exact: true,
                    budget_hit: false,
                    bound: BoundKind::Exact,
                };
            }

            // Beta cutoff (fail-high)
            if beta < 1.0 - EPS && best_ev >= beta - EPS {
                ctx.depth_memo
                    .insert((depth, min_det_rank, key), (best_ev, best_exact, BoundKind::Lower));
                return DepthSearchResult {
                    ev: best_ev,
                    exact: best_exact,
                    budget_hit: false,
                    bound: BoundKind::Lower,
                };
            }
        }

        // Fail-low: no action beat alpha -> return tightest sound upper bound across all actions
        if best_ev < 0.0 || (alpha > EPS && best_ev <= alpha + EPS) {
            let proved_exact = !skipped_shallow_phone && all_actions_exact;
            let raw_ub = best_ev.max(max_upper);
            let fail_low_ub = if raw_ub < 0.0 {
                alpha
            } else {
                raw_ub.clamp(0.0, 1.0)
            };
            ctx.depth_memo.insert(
                (depth, min_det_rank, key),
                (fail_low_ub, proved_exact, BoundKind::Upper),
            );
            return DepthSearchResult {
                ev: fail_low_ub,
                exact: proved_exact,
                budget_hit: false,
                bound: BoundKind::Upper,
            };
        }

        let node_exact = !skipped_shallow_phone && all_actions_exact && best_exact;
        if min_det_rank == 0 && node_exact {
            ctx.insert_exact(key, best_ev);
        } else {
            ctx.depth_memo
                .insert((depth, min_det_rank, key), (best_ev, node_exact, BoundKind::Exact));
        }

        DepthSearchResult {
            ev: best_ev,
            exact: node_exact,
            budget_hit: false,
            bound: BoundKind::Exact,
        }
    } else {
        // MIN node (Human Player minimizing Dealer's win probability)
        let mut best_ev = 2.0_f64;
        let mut min_lower = 2.0_f64;
        let mut cur_beta = beta;
        let mut best_exact = false;
        let mut all_actions_exact = true;

        for action in &actions {
            let next_det_rank = if let Some(rank) = det_commute_rank(action.kind) {
                if rank < min_det_rank {
                    continue;
                }
                rank
            } else {
                0
            };

            let branches = get_action_transitions(state, action);
            let child_allow_quiesce = !matches!(action.kind, ActionKind::Shoot { .. });

            let (action_ev, action_exact, action_bound) = if branches.len() == 1 {
                let res = search_depth(
                    &branches[0].next_state,
                    depth - 1,
                    alpha,
                    cur_beta,
                    next_det_rank,
                    child_allow_quiesce,
                    ctx,
                );
                if res.budget_hit {
                    return DepthSearchResult {
                        ev: 0.0,
                        exact: false,
                        budget_hit: true,
                        bound: BoundKind::Exact,
                    };
                }
                (res.ev, res.exact, res.bound)
            } else {
                let use_star1 = depth >= 3;
                let mut ev = 0.0;
                let mut rem_prob = 1.0;
                let mut act_exact = true;
                let mut any_lower = false;

                for b in &branches {
                    rem_prob = (rem_prob - b.prob).max(0.0);
                    let child_beta = if use_star1 && cur_beta < 1.0 - EPS && b.prob > EPS {
                        ((cur_beta - ev) / b.prob).clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                    // One-sided Star1 [0.0, child_beta] guarantees children never return Upper
                    let res = search_depth(
                        &b.next_state,
                        depth - 1,
                        0.0,
                        child_beta,
                        next_det_rank,
                        child_allow_quiesce,
                        ctx,
                    );
                    if res.budget_hit {
                        return DepthSearchResult {
                            ev: 0.0,
                            exact: false,
                            budget_hit: true,
                            bound: BoundKind::Exact,
                        };
                    }
                    ev += b.prob * res.ev;
                    if !res.exact {
                        act_exact = false;
                    }
                    if res.bound == BoundKind::Lower {
                        any_lower = true;
                    }

                    if use_star1 && rem_prob > EPS && cur_beta < 1.0 - EPS && ev >= cur_beta - EPS {
                        any_lower = true;
                        break;
                    }
                }
                let bnd = if any_lower {
                    BoundKind::Lower
                } else {
                    BoundKind::Exact
                };
                (ev, act_exact, bnd)
            };

            if !action_exact {
                all_actions_exact = false;
            }

            if action_bound == BoundKind::Lower {
                if action_ev < min_lower {
                    min_lower = action_ev;
                }
                continue;
            }

            if action_ev < best_ev {
                best_ev = action_ev;
                best_exact = action_exact;
                if best_ev < cur_beta {
                    cur_beta = best_ev;
                }
            } else if (action_ev - best_ev).abs() <= EPS && action_exact {
                best_exact = true;
            }

            // Exact 0.0 Human-win short-circuit
            if best_ev <= EPS && best_exact {
                ctx.insert_exact(key, 0.0);
                return DepthSearchResult {
                    ev: 0.0,
                    exact: true,
                    budget_hit: false,
                    bound: BoundKind::Exact,
                };
            }

            // Alpha cutoff (fail-low for MIN)
            if alpha > EPS && best_ev <= alpha + EPS {
                ctx.depth_memo
                    .insert((depth, min_det_rank, key), (best_ev, best_exact, BoundKind::Upper));
                return DepthSearchResult {
                    ev: best_ev,
                    exact: best_exact,
                    budget_hit: false,
                    bound: BoundKind::Upper,
                };
            }
        }

        // Fail-high for MIN: no action beat beta -> return tightest sound lower bound across all actions
        if best_ev > 1.5 || (beta < 1.0 - EPS && best_ev >= beta - EPS) {
            let raw_lb = best_ev.min(min_lower);
            let fail_high_lb = if raw_lb > 1.5 {
                beta
            } else {
                raw_lb.clamp(0.0, 1.0)
            };
            ctx.depth_memo.insert(
                (depth, min_det_rank, key),
                (fail_high_lb, all_actions_exact, BoundKind::Lower),
            );
            return DepthSearchResult {
                ev: fail_high_lb,
                exact: all_actions_exact,
                budget_hit: false,
                bound: BoundKind::Lower,
            };
        }

        let node_exact = all_actions_exact && best_exact;
        if min_det_rank == 0 && node_exact {
            ctx.insert_exact(key, best_ev);
        } else {
            ctx.depth_memo
                .insert((depth, min_det_rank, key), (best_ev, node_exact, BoundKind::Exact));
        }

        DepthSearchResult {
            ev: best_ev,
            exact: node_exact,
            budget_hit: false,
            bound: BoundKind::Exact,
        }
    }
}

#[inline]
fn eval_post_shot(state: &GameState, heur: &HeuristicConfig) -> f64 {
    if state.player_hp == 0 {
        1.0
    } else if state.dealer_hp == 0 {
        0.0
    } else {
        evaluate_heuristic_with(state, heur)
    }
}

/// Zero-alloc combo quiescence extension at `depth == 0` (symmetric for Dealer MAX and Human MIN).
/// Finishes active mid-combo states (`is_sawed || is_inverted || actor_knows_slot0`) so horizon
/// cutoffs never reward sloppy blind-saw or blind-invert sequences over peeking first.
fn quiesce_eval(state: &GameState, q_depth: u8, ctx: &mut SearchContext<'_>) -> Option<f64> {
    if state.player_hp == 0 {
        return Some(1.0);
    }
    if state.dealer_hp == 0 {
        return Some(0.0);
    }
    let actor = state.turn;
    if state.total_shells() == 0
        || q_depth == 0
        || !(state.is_sawed || state.is_inverted || actor_knows_slot0(state, actor))
    {
        return Some(evaluate_heuristic_with(state, ctx.heur));
    }

    if ctx.check_budget() {
        return None;
    }
    ctx.used += 1;

    let is_max = actor == TurnOwner::Dealer;
    let pick_better = |cur: f64, cand: f64| if is_max { cur.max(cand) } else { cur.min(cand) };
    let is_winning = |v: f64| if is_max { v >= 1.0 - EPS } else { v <= EPS };
    let win_val = if is_max { 1.0 } else { 0.0 };

    let p_live = get_physical_slot0_live_prob(state);
    let ai = state.actor_items(actor);
    let oi = state.opponent_items(actor);
    let has_adr = ai.get(ItemKey::Adrenaline) > 0;
    let opp = actor.opponent();
    let opp_hp = state.opponent_hp(actor);
    let mut best = if is_max { 0.0_f64 } else { 1.0_f64 };

    if p_live >= 1.0 - EPS {
        let ns_shoot = apply_shot(state, actor, opp, true);
        best = pick_better(best, eval_post_shot(&ns_shoot, ctx.heur));
        if is_winning(best) {
            return Some(win_val);
        }

        if !state.is_sawed && opp_hp > 1 && q_depth >= 2 {
            if ai.get(ItemKey::Saw) > 0 {
                let mut base = *state;
                base.actor_items_mut(actor).dec(ItemKey::Saw);
                base.is_sawed = true;
                let v = quiesce_eval(&base, q_depth - 1, ctx)?;
                best = pick_better(best, v);
                if is_winning(best) {
                    return Some(win_val);
                }
            }
            if has_adr && oi.get(ItemKey::Saw) > 0 {
                let mut base = *state;
                base.actor_items_mut(actor).dec(ItemKey::Adrenaline);
                base.opponent_items_mut(actor).dec(ItemKey::Saw);
                base.is_sawed = true;
                let v = quiesce_eval(&base, q_depth - 1, ctx)?;
                best = pick_better(best, v);
                if is_winning(best) {
                    return Some(win_val);
                }
            }
        }
        return Some(best);
    }

    if p_live <= EPS {
        let ns_self = apply_shot(state, actor, actor, false);
        best = pick_better(best, eval_post_shot(&ns_self, ctx.heur));

        if !state.is_inverted && q_depth >= 2 {
            if ai.get(ItemKey::Inv) > 0 {
                let mut base = *state;
                base.actor_items_mut(actor).dec(ItemKey::Inv);
                let ns_inv = apply_inverter_effect(&base);
                let v = quiesce_eval(&ns_inv, q_depth - 1, ctx)?;
                best = pick_better(best, v);
                if is_winning(best) {
                    return Some(win_val);
                }
            }
            if has_adr && oi.get(ItemKey::Inv) > 0 {
                let mut base = *state;
                base.actor_items_mut(actor).dec(ItemKey::Adrenaline);
                base.opponent_items_mut(actor).dec(ItemKey::Inv);
                let ns_inv = apply_inverter_effect(&base);
                let v = quiesce_eval(&ns_inv, q_depth - 1, ctx)?;
                best = pick_better(best, v);
                if is_winning(best) {
                    return Some(win_val);
                }
            }
        }

        if state.is_sawed && ai.get(ItemKey::Beer) > 0 {
            let mut base = *state;
            base.actor_items_mut(actor).dec(ItemKey::Beer);
            let ns_beer = pop_slot0(&base, false, false);
            let v = if ns_beer.total_shells() > 0 && q_depth >= 2 {
                quiesce_eval(&ns_beer, q_depth - 1, ctx)?
            } else {
                eval_post_shot(&ns_beer, ctx.heur)
            };
            best = pick_better(best, v);
        }

        return Some(best);
    }

    // Stochastic slot 0 while sawed or blind-inverted: resolve current chamber so leaf scores stay honest
    let o_live = apply_shot(state, actor, opp, true);
    let o_blank = apply_shot(state, actor, opp, false);
    let ev_opp =
        p_live * eval_post_shot(&o_live, ctx.heur) + (1.0 - p_live) * eval_post_shot(&o_blank, ctx.heur);
    best = pick_better(best, ev_opp);

    let s_live = apply_shot(state, actor, actor, true);
    let s_blank = apply_shot(state, actor, actor, false);
    let ev_self =
        p_live * eval_post_shot(&s_live, ctx.heur) + (1.0 - p_live) * eval_post_shot(&s_blank, ctx.heur);
    best = pick_better(best, ev_self);

    if !actor_knows_slot0(state, actor) && q_depth >= 2 {
        if ai.get(ItemKey::Mag) > 0 {
            let mut base = *state;
            base.actor_items_mut(actor).dec(ItemKey::Mag);
            let ns_live = resolve_mag_reveal(&base, actor, true);
            let ns_blank = resolve_mag_reveal(&base, actor, false);
            let v_live = quiesce_eval(&ns_live, q_depth - 1, ctx)?;
            let v_blank = quiesce_eval(&ns_blank, q_depth - 1, ctx)?;
            best = pick_better(best, p_live * v_live + (1.0 - p_live) * v_blank);
        }
        if has_adr && oi.get(ItemKey::Mag) > 0 {
            let mut base = *state;
            base.actor_items_mut(actor).dec(ItemKey::Adrenaline);
            base.opponent_items_mut(actor).dec(ItemKey::Mag);
            let ns_live = resolve_mag_reveal(&base, actor, true);
            let ns_blank = resolve_mag_reveal(&base, actor, false);
            let v_live = quiesce_eval(&ns_live, q_depth - 1, ctx)?;
            let v_blank = quiesce_eval(&ns_blank, q_depth - 1, ctx)?;
            best = pick_better(best, p_live * v_live + (1.0 - p_live) * v_blank);
        }
        if state.is_sawed && !state.is_inverted && ai.get(ItemKey::Inv) > 0 {
            let mut base = *state;
            base.actor_items_mut(actor).dec(ItemKey::Inv);
            let ns_inv = apply_inverter_effect(&base);
            let v = quiesce_eval(&ns_inv, q_depth - 1, ctx)?;
            best = pick_better(best, v);
        }
    }

    Some(best)
}

/// Info-first & polarity-aware tie-breaking (applied ONLY when EV diff <= 1e-5):
/// - Guaranteed blank (p_live <= EPS): NEVER shoot opponent on a tie (Shoot(Self)=1, Shoot(Opp)=9).
/// - Guaranteed live (p_live >= 1 - EPS): Shoot(Opp)=1, Shoot(Self)=9.
/// - Stochastic: prefer Shoot(Self) if p_live < 0.5, else Shoot(Opp).
fn tie_break_rank(state: &GameState, action: &Action, branches: &[ActionBranch]) -> u8 {
    let actor = state.turn;
    if !branches.is_empty() && branches.iter().all(|b| b.next_state.opponent_hp(actor) == 0) {
        return 0;
    }

    let can_heal = state.actor_hp(actor) < state.max_hp;
    let p_live = get_physical_slot0_live_prob(state);
    let slot0_stochastic = is_prob_stochastic(p_live);
    let slot0_unknown = !actor_knows_slot0(state, actor);

    match action.kind {
        ActionKind::Shoot {
            target: ShootTarget::Opponent,
        } => {
            if p_live <= EPS {
                9
            } else if p_live < 0.5 - EPS {
                2
            } else {
                1
            }
        }
        ActionKind::Shoot {
            target: ShootTarget::SelfTarget,
        } => {
            if p_live >= 1.0 - EPS {
                9
            } else if p_live < 0.5 - EPS {
                1
            } else {
                2
            }
        }
        ActionKind::Item {
            item: ItemKey::Mag | ItemKey::Phone,
        } => 3,
        ActionKind::Adrenaline {
            steal: ItemKey::Mag,
        } if slot0_unknown && slot0_stochastic => 3,
        ActionKind::Adrenaline {
            steal: ItemKey::Phone,
        } => 3,
        ActionKind::Item {
            item: ItemKey::Cuff,
        }
        | ActionKind::Adrenaline {
            steal: ItemKey::Cuff,
        } => 4,
        ActionKind::Item {
            item: ItemKey::Cig | ItemKey::Med,
        } => {
            if can_heal {
                4
            } else {
                8
            }
        }
        ActionKind::Adrenaline {
            steal: ItemKey::Cig | ItemKey::Med,
        } => {
            if can_heal {
                4
            } else {
                7
            }
        }
        ActionKind::Item { item: ItemKey::Inv }
        | ActionKind::Adrenaline {
            steal: ItemKey::Inv,
        } if slot0_unknown && !state.is_inverted && slot0_stochastic => 6,
        ActionKind::Item { .. } => 5,
        ActionKind::Adrenaline { .. } => 5,
    }
}

fn check_terminal(
    state: &GameState,
    t0: Instant,
    slot0_live_prob: f64,
    heur: &HeuristicConfig,
) -> Option<SolveResult> {
    if state.player_hp == 0 {
        return Some(SolveResult {
            terminal: Some(TerminalKind::DealerWin),
            dealer_win_prob: 1.0,
            ms: t0.elapsed().as_secs_f64() * 1000.0,
            nodes_visited: 0,
            depth_reached: 0,
            threads_used: 1,
            truncated: false,
            slot0_live_prob,
            ranked: Vec::new(),
        });
    }
    if state.dealer_hp == 0 {
        return Some(SolveResult {
            terminal: Some(TerminalKind::DealerLoss),
            dealer_win_prob: 0.0,
            ms: t0.elapsed().as_secs_f64() * 1000.0,
            nodes_visited: 0,
            depth_reached: 0,
            threads_used: 1,
            truncated: false,
            slot0_live_prob,
            ranked: Vec::new(),
        });
    }
    if state.total_shells() == 0 {
        return Some(SolveResult {
            terminal: Some(TerminalKind::Reload),
            dealer_win_prob: evaluate_heuristic_with(state, heur),
            ms: t0.elapsed().as_secs_f64() * 1000.0,
            nodes_visited: 0,
            depth_reached: 0,
            threads_used: 1,
            truncated: false,
            slot0_live_prob: 0.0,
            ranked: Vec::new(),
        });
    }
    None
}

fn init_depth0(
    branches_per_action: &[Vec<ActionBranch>],
    exact_memo: &ExactMemo,
    heur: &HeuristicConfig,
) -> (Vec<f64>, Vec<bool>, Vec<usize>) {
    let n = branches_per_action.len();
    let mut best_evs = vec![0.0_f64; n];
    let mut action_exact = vec![false; n];
    let mut action_nodes = vec![0usize; n];

    for i in 0..n {
        let branches = &branches_per_action[i];
        let mut ev0 = 0.0;
        let mut exact0 = true;

        for b in branches {
            let ns = &b.next_state;
            let val = if ns.player_hp == 0 {
                1.0
            } else if ns.dealer_hp == 0 {
                0.0
            } else if ns.total_shells() == 0 {
                evaluate_heuristic_with(ns, heur)
            } else if let Some(&cached) = exact_memo.get(&serialize_state(ns)) {
                cached
            } else {
                exact0 = false;
                evaluate_heuristic_with(ns, heur)
            };
            ev0 += b.prob * val;
        }

        best_evs[i] = ev0;
        action_exact[i] = exact0;
        action_nodes[i] = branches.len();
    }

    (best_evs, action_exact, action_nodes)
}

#[allow(dead_code)]
pub fn solve(state: &GameState) -> SolveResult {
    let mut memo = ExactMemo::default();
    solve_with_options(state, DEFAULT_NODE_BUDGET, &mut memo)
}

/// Deterministic single-threaded node-budget solver (for unit tests & verification).
pub fn solve_with_options(
    state: &GameState,
    node_budget: usize,
    exact_memo: &mut ExactMemo,
) -> SolveResult {
    solve_with_heuristic(state, node_budget, exact_memo, &DEFAULT_HEURISTIC)
}

/// Deterministic single-threaded node-budget solver using a custom heuristic config (for arena tuning).
pub fn solve_with_heuristic(
    state: &GameState,
    node_budget: usize,
    exact_memo: &mut ExactMemo,
    heur: &HeuristicConfig,
) -> SolveResult {
    let mut state = *state;
    deduce_known_slots(&mut state);
    let state = &state;
    let t0 = Instant::now();
    let slot0_live_prob = get_physical_slot0_live_prob(state);

    if let Some(term) = check_terminal(state, t0, slot0_live_prob, heur) {
        return term;
    }

    let total_budget = node_budget.max(1);
    let actions = get_legal_actions(state);
    let branches_per_action: Vec<Vec<ActionBranch>> = actions
        .iter()
        .map(|a| get_action_transitions(state, a))
        .collect();

    let n = actions.len();
    let (mut best_evs, mut action_exact, mut action_nodes) =
        init_depth0(&branches_per_action, exact_memo, heur);

    let mut ctx = SearchContext {
        shared_exact: exact_memo,
        local_exact: FxHashMap::default(),
        depth_memo: FxHashMap::default(),
        heur,
        node_budget: total_budget,
        deadline: None,
        stop_flag: None,
        used: 0,
    };

    let mut depth_reached = 0u8;

    for d in DEPTH_SCHEDULE {
        let remaining_indices: Vec<usize> = (0..n).filter(|&i| !action_exact[i]).collect();
        if remaining_indices.is_empty() || ctx.used >= ctx.node_budget {
            break;
        }

        let mut iter_evs: Vec<(usize, f64, bool)> = Vec::with_capacity(remaining_indices.len());
        let mut iter_aborted = false;

        for &idx in &remaining_indices {
            let branches = &branches_per_action[idx];
            let nodes_before = ctx.used;

            let mut ev = 0.0;
            let mut all_branches_exact = true;
            let allow_q = !matches!(actions[idx].kind, ActionKind::Shoot { .. });

            for b in branches {
                let res = search_depth(&b.next_state, d, 0.0, 1.0, 0, allow_q, &mut ctx);
                if res.budget_hit {
                    iter_aborted = true;
                    break;
                }
                ev += b.prob * res.ev;
                if !res.exact {
                    all_branches_exact = false;
                }
            }

            action_nodes[idx] += ctx.used - nodes_before;
            if iter_aborted {
                break;
            }

            if all_branches_exact {
                best_evs[idx] = ev;
                action_exact[idx] = true;
            }
            iter_evs.push((idx, ev, all_branches_exact));
        }

        if !iter_aborted {
            depth_reached = d;
            for (idx, ev, is_exact) in iter_evs {
                best_evs[idx] = ev;
                action_exact[idx] = is_exact;
            }
        } else {
            break;
        }
    }

    let nodes_visited = ctx.used;
    exact_memo.extend(ctx.local_exact);

    finalize_solve_result(
        state,
        actions,
        branches_per_action,
        best_evs,
        action_exact,
        action_nodes,
        nodes_visited,
        depth_reached,
        1,
        t0,
        slot0_live_prob,
        heur,
    )
}

/// Multi-threaded time-budgeted Adversarial Expectiminimax solver (live Hardcore Dealer engine).
/// Commits uniform-depth iterations atomically to prevent ranking distortion; never pollutes `exact_memo`.
pub fn solve_deep_parallel(
    state: &GameState,
    time_budget_ms: u64,
    exact_memo: &mut ExactMemo,
) -> SolveResult {
    let heur = &DEFAULT_HEURISTIC;
    let mut state = *state;
    deduce_known_slots(&mut state);
    let state = &state;
    let t0 = Instant::now();
    let slot0_live_prob = get_physical_slot0_live_prob(state);

    if let Some(term) = check_terminal(state, t0, slot0_live_prob, heur) {
        return term;
    }

    let actions = get_legal_actions(state);
    let branches_per_action: Vec<Vec<ActionBranch>> = actions
        .iter()
        .map(|a| get_action_transitions(state, a))
        .collect();

    let n = actions.len();
    let (mut best_evs, mut action_exact, mut action_nodes) =
        init_depth0(&branches_per_action, exact_memo, heur);

    let deadline = t0 + Duration::from_millis(time_budget_ms.max(10));
    let max_hw_threads = std::thread::available_parallelism()
        .map(|p| p.get())
        .unwrap_or(4)
        .min(24);

    let mut total_nodes_visited = 0usize;
    let mut depth_reached = 0u8;
    let mut max_threads_used = 1usize;

    for d in DEPTH_SCHEDULE {
        let remaining_indices: Vec<usize> = (0..n).filter(|&i| !action_exact[i]).collect();
        if remaining_indices.is_empty() || Instant::now() >= deadline {
            break;
        }

        let stop_flag = AtomicBool::new(false);
        let shared_ref: &ExactMemo = exact_memo;
        let actions_ref: &[Action] = &actions;
        let branches_ref: &[Vec<ActionBranch>] = &branches_per_action;

        let use_parallel = d >= 3 && remaining_indices.len() >= 2 && max_hw_threads >= 2;

        struct WorkerOut {
            idx: usize,
            ev: f64,
            exact: bool,
            aborted: bool,
            nodes: usize,
            local_exact: ExactMemo,
        }

        let results: Vec<WorkerOut> = if !use_parallel {
            let mut ctx = SearchContext {
                shared_exact: shared_ref,
                local_exact: FxHashMap::default(),
                depth_memo: FxHashMap::default(),
                heur,
                node_budget: usize::MAX,
                deadline: Some(deadline),
                stop_flag: Some(&stop_flag),
                used: 0,
            };
            let mut outs = Vec::with_capacity(remaining_indices.len());
            for &idx in &remaining_indices {
                let branches = &branches_ref[idx];
                let before = ctx.used;
                let mut ev = 0.0;
                let mut all_ex = true;
                let mut aborted = false;

                let allow_q = !matches!(actions_ref[idx].kind, ActionKind::Shoot { .. });
                for b in branches {
                    let res = search_depth(&b.next_state, d, 0.0, 1.0, 0, allow_q, &mut ctx);
                    if res.budget_hit {
                        aborted = true;
                        break;
                    }
                    ev += b.prob * res.ev;
                    if !res.exact {
                        all_ex = false;
                    }
                }
                outs.push(WorkerOut {
                    idx,
                    ev,
                    exact: all_ex && !aborted,
                    aborted,
                    nodes: ctx.used - before,
                    local_exact: FxHashMap::default(),
                });
                if aborted {
                    break;
                }
            }
            if let Some(last) = outs.last_mut() {
                last.local_exact = ctx.local_exact;
            }
            outs
        } else {
            let worker_count = remaining_indices.len().min(max_hw_threads);
            max_threads_used = max_threads_used.max(worker_count);

            let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); worker_count];
            for (pos, &idx) in remaining_indices.iter().enumerate() {
                buckets[pos % worker_count].push(idx);
            }

            let stop_ref = &stop_flag;
            std::thread::scope(|s| {
                let handles: Vec<_> = buckets
                    .into_iter()
                    .map(|bucket| {
                        s.spawn(move || {
                            let mut ctx = SearchContext {
                                shared_exact: shared_ref,
                                local_exact: FxHashMap::default(),
                                depth_memo: FxHashMap::default(),
                                heur,
                                node_budget: usize::MAX,
                                deadline: Some(deadline),
                                stop_flag: Some(stop_ref),
                                used: 0,
                            };
                            let mut outs = Vec::with_capacity(bucket.len());
                            for idx in bucket {
                                let branches = &branches_ref[idx];
                                let before = ctx.used;
                                let mut ev = 0.0;
                                let mut all_ex = true;
                                let mut aborted = false;

                                let allow_q =
                                    !matches!(actions_ref[idx].kind, ActionKind::Shoot { .. });
                                for b in branches {
                                    let res = search_depth(
                                        &b.next_state,
                                        d,
                                        0.0,
                                        1.0,
                                        0,
                                        allow_q,
                                        &mut ctx,
                                    );
                                    if res.budget_hit {
                                        aborted = true;
                                        break;
                                    }
                                    ev += b.prob * res.ev;
                                    if !res.exact {
                                        all_ex = false;
                                    }
                                }
                                outs.push(WorkerOut {
                                    idx,
                                    ev,
                                    exact: all_ex && !aborted,
                                    aborted,
                                    nodes: ctx.used - before,
                                    local_exact: FxHashMap::default(),
                                });
                                if aborted {
                                    break;
                                }
                            }
                            if let Some(last) = outs.last_mut() {
                                last.local_exact = ctx.local_exact;
                            }
                            outs
                        })
                    })
                    .collect();

                let mut all_outs = Vec::with_capacity(remaining_indices.len());
                for h in handles {
                    if let Ok(mut chunk) = h.join() {
                        all_outs.append(&mut chunk);
                    }
                }
                all_outs
            })
        };

        let mut iter_aborted = results.len() < remaining_indices.len();
        for out in &results {
            total_nodes_visited += out.nodes;
            action_nodes[out.idx] += out.nodes;
            if out.aborted {
                iter_aborted = true;
            }
        }

        let mut commit_list = Vec::with_capacity(results.len());
        for out in results {
            exact_memo.extend(out.local_exact);
            if !out.aborted {
                if out.exact {
                    best_evs[out.idx] = out.ev;
                    action_exact[out.idx] = true;
                }
                commit_list.push((out.idx, out.ev, out.exact));
            }
        }

        if !iter_aborted {
            depth_reached = d;
            for (idx, ev, is_exact) in commit_list {
                best_evs[idx] = ev;
                action_exact[idx] = is_exact;
            }
        } else {
            break;
        }
    }

    finalize_solve_result(
        state,
        actions,
        branches_per_action,
        best_evs,
        action_exact,
        action_nodes,
        total_nodes_visited,
        depth_reached,
        max_threads_used,
        t0,
        slot0_live_prob,
        heur,
    )
}

#[allow(clippy::too_many_arguments)]
fn finalize_solve_result(
    state: &GameState,
    actions: Vec<Action>,
    branches_per_action: Vec<Vec<ActionBranch>>,
    best_evs: Vec<f64>,
    action_exact: Vec<bool>,
    action_nodes: Vec<usize>,
    nodes_visited: usize,
    depth_reached: u8,
    threads_used: usize,
    t0: Instant,
    slot0_live_prob: f64,
    heur: &HeuristicConfig,
) -> SolveResult {
    let n = actions.len();
    let is_max = state.turn == TurnOwner::Dealer;
    let tb_ranks: Vec<u8> = (0..n)
        .map(|i| tie_break_rank(state, &actions[i], &branches_per_action[i]))
        .collect();

    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| {
        let diff = if is_max {
            best_evs[b] - best_evs[a]
        } else {
            best_evs[a] - best_evs[b]
        };
        if diff.abs() > TIE_EPS {
            diff.total_cmp(&0.0)
        } else {
            tb_ranks[a].cmp(&tb_ranks[b])
        }
    });

    let any_truncated = action_exact.iter().any(|&ex| !ex);
    let mut ranked = Vec::with_capacity(n);
    for &idx in &order {
        ranked.push(RankedAction {
            action: actions[idx].clone(),
            ev: best_evs[idx],
            truncated: !action_exact[idx],
            nodes_used: action_nodes[idx],
        });
    }

    let best_ev = ranked
        .first()
        .map(|r| r.ev)
        .unwrap_or_else(|| evaluate_heuristic_with(state, heur));

    SolveResult {
        terminal: None,
        dealer_win_prob: best_ev,
        ms: t0.elapsed().as_secs_f64() * 1000.0,
        nodes_visited,
        depth_reached,
        threads_used,
        truncated: any_truncated,
        slot0_live_prob,
        ranked,
    }
}
