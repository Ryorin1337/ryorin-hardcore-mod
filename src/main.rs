#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use ryorin_hardcore_solver::engine;

use std::io::Read;

use serde::{Deserialize, Serialize};

use crate::engine::constants::DEFAULT_THINK_TIME_MS;
use crate::engine::probability::validate_state;
use crate::engine::solver::{solve_deep_parallel, ExactMemo};
use crate::engine::types::{
    ActionKind, GameState, ItemCounts, ItemKey, ShootTarget, SlotKnowledge, TurnOwner, MAX_SHELLS,
    NUM_ITEMS,
};

#[derive(Deserialize)]
struct SolveRequest {
    max_hp: u8,
    dealer_hp: u8,
    player_hp: u8,
    live: u8,
    blank: u8,
    #[serde(default)]
    known: Vec<u8>,
    #[serde(default)]
    is_inverted: bool,
    #[serde(default)]
    is_sawed: bool,
    #[serde(default)]
    dealer_cuff: u8,
    #[serde(default)]
    player_cuff: u8,
    #[serde(default)]
    dealer_goes_first: bool,
    #[serde(default)]
    dealer_items: Option<[u8; NUM_ITEMS]>,
    #[serde(default)]
    player_items: Option<[u8; NUM_ITEMS]>,
    #[serde(default)]
    dealer_item_names: Option<Vec<String>>,
    #[serde(default)]
    player_item_names: Option<Vec<String>>,
    #[serde(default)]
    time_budget_ms: Option<u64>,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum GodotAction {
    Shoot { target: &'static str },
    Item { item: &'static str },
    Adrenaline { steal: &'static str },
}

#[derive(Serialize)]
struct TopActionOut {
    label: String,
    ev: f64,
    truncated: bool,
}

#[derive(Serialize)]
struct SolveResponse {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    action: Option<GodotAction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    action_label: Option<String>,
    dealer_win_prob: f64,
    slot0_live_prob: f64,
    depth_reached: u8,
    nodes_visited: usize,
    ms: f64,
    threads_used: usize,
    truncated: bool,
    top_actions: Vec<TopActionOut>,
}

fn parse_items(counts: Option<[u8; NUM_ITEMS]>, names: Option<Vec<String>>) -> ItemCounts {
    if let Some(arr) = counts {
        return ItemCounts(arr);
    }
    let mut ic = ItemCounts::empty();
    if let Some(list) = names {
        for s in list {
            if let Some(k) = ItemKey::from_godot_name(&s) {
                ic.inc(k);
            }
        }
    }
    ic
}

fn error_response(msg: impl Into<String>) -> SolveResponse {
    SolveResponse {
        ok: false,
        error: Some(msg.into()),
        action: None,
        action_label: None,
        dealer_win_prob: 0.5,
        slot0_live_prob: 0.5,
        depth_reached: 0,
        nodes_visited: 0,
        ms: 0.0,
        threads_used: 1,
        truncated: false,
        top_actions: Vec::new(),
    }
}

fn handle_request(raw_json: &str) -> SolveResponse {
    let req: SolveRequest = match serde_json::from_str(raw_json) {
        Ok(r) => r,
        Err(e) => return error_response(format!("invalid json: {e}")),
    };

    let mut known = [0u8; MAX_SHELLS];
    for (i, &v) in req.known.iter().take(MAX_SHELLS).enumerate() {
        known[i] = if v <= 2 { v } else { 0 };
    }

    let state = GameState {
        max_hp: req.max_hp.clamp(1, 6),
        dealer_hp: req.dealer_hp.min(req.max_hp.clamp(1, 6)),
        player_hp: req.player_hp.min(req.max_hp.clamp(1, 6)),
        live: req.live,
        blank: req.blank,
        known,
        opp_slot0: SlotKnowledge::Unknown,
        is_inverted: req.is_inverted,
        is_sawed: req.is_sawed,
        dealer_cuff: req.dealer_cuff.min(2),
        player_cuff: req.player_cuff.min(2),
        turn: TurnOwner::Dealer,
        dealer_goes_first: req.dealer_goes_first,
        dealer_items: parse_items(req.dealer_items, req.dealer_item_names),
        player_items: parse_items(req.player_items, req.player_item_names),
    };

    if let Err(e) = validate_state(&state) {
        return error_response(e);
    }

    let budget_ms = req.time_budget_ms.unwrap_or(DEFAULT_THINK_TIME_MS).clamp(10, 2000);
    let mut memo = ExactMemo::default();
    let res = solve_deep_parallel(&state, budget_ms, &mut memo);

    let (best_action, best_label) = match res.ranked.first() {
        Some(top) => {
            let ga = match top.action.kind {
                ActionKind::Shoot {
                    target: ShootTarget::Opponent,
                } => GodotAction::Shoot { target: "player" },
                ActionKind::Shoot {
                    target: ShootTarget::SelfTarget,
                } => GodotAction::Shoot { target: "self" },
                ActionKind::Item { item } => GodotAction::Item {
                    item: item.godot_name(),
                },
                ActionKind::Adrenaline { steal } => GodotAction::Adrenaline {
                    steal: steal.godot_name(),
                },
            };
            (Some(ga), Some(top.action.kind.dealer_debug_label()))
        }
        None => (None, None),
    };

    let top_actions = res
        .ranked
        .iter()
        .take(5)
        .map(|r| TopActionOut {
            label: r.action.kind.dealer_debug_label(),
            ev: r.ev,
            truncated: r.truncated,
        })
        .collect();

    SolveResponse {
        ok: true,
        error: None,
        action: best_action,
        action_label: best_label,
        dealer_win_prob: res.dealer_win_prob,
        slot0_live_prob: res.slot0_live_prob,
        depth_reached: res.depth_reached,
        nodes_visited: res.nodes_visited,
        ms: res.ms,
        threads_used: res.threads_used,
        truncated: res.truncated,
        top_actions,
    }
}

fn decode_base64(input: &str) -> Result<String, String> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\r' | b'\n' | b' ' | b'\t' => continue,
            _ => return Err(format!("invalid base64 byte: {b}")),
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    String::from_utf8(out).map_err(|e| format!("invalid utf8 in base64: {e}"))
}

fn read_input_json() -> Result<String, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" | "-j" => {
                if i + 1 < args.len() {
                    return Ok(args[i + 1].clone());
                }
                return Err("missing value after --json".into());
            }
            "--b64" | "-b" => {
                if i + 1 < args.len() {
                    return decode_base64(&args[i + 1]);
                }
                return Err("missing value after --b64".into());
            }
            "--file" | "-f" => {
                if i + 1 < args.len() {
                    return std::fs::read_to_string(&args[i + 1])
                        .map_err(|e| format!("failed to read input file: {e}"));
                }
                return Err("missing value after --file".into());
            }
            "--stdin" => {
                let mut buf = String::new();
                std::io::stdin()
                    .read_to_string(&mut buf)
                    .map_err(|e| format!("failed to read stdin: {e}"))?;
                return Ok(buf);
            }
            "--version" | "-v" => {
                println!(r#"{{"ok":true,"version":"0.1.0"}}"#);
                std::process::exit(0);
            }
            _ => {
                // Allow passing raw JSON directly as first positional argument
                if args[i].trim_start().starts_with('{') {
                    return Ok(args[i].clone());
                }
            }
        }
        i += 1;
    }

    let mut buf = String::new();
    std::io::stdin()
        .read_to_string(&mut buf)
        .map_err(|e| format!("failed to read stdin: {e}"))?;
    if buf.trim().is_empty() {
        return Err("no input json provided (use --json, --file, or stdin)".into());
    }
    Ok(buf)
}

fn main() {
    let resp = match read_input_json() {
        Ok(raw) => handle_request(&raw),
        Err(e) => error_response(e),
    };
    if let Ok(line) = serde_json::to_string(&resp) {
        println!("{line}");
    }
}
