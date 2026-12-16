use serde::{Deserialize, Serialize};

pub const NUM_ITEMS: usize = 9;
pub const MAX_SHELLS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKey {
    Mag = 0,
    Saw = 1,
    Beer = 2,
    Cuff = 3,
    Cig = 4,
    Inv = 5,
    Adrenaline = 6,
    Med = 7,
    Phone = 8,
}

impl ItemKey {
    pub const ALL: [ItemKey; NUM_ITEMS] = [
        ItemKey::Mag,
        ItemKey::Saw,
        ItemKey::Beer,
        ItemKey::Cuff,
        ItemKey::Cig,
        ItemKey::Inv,
        ItemKey::Adrenaline,
        ItemKey::Med,
        ItemKey::Phone,
    ];

    pub const STEALABLE: [ItemKey; 8] = [
        ItemKey::Mag,
        ItemKey::Saw,
        ItemKey::Beer,
        ItemKey::Cuff,
        ItemKey::Cig,
        ItemKey::Inv,
        ItemKey::Med,
        ItemKey::Phone,
    ];

    #[inline]
    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn short_en(self) -> &'static str {
        match self {
            ItemKey::Mag => "mag",
            ItemKey::Saw => "saw",
            ItemKey::Beer => "beer",
            ItemKey::Cuff => "cuff",
            ItemKey::Cig => "cig",
            ItemKey::Inv => "inv",
            ItemKey::Adrenaline => "adrenaline",
            ItemKey::Med => "med",
            ItemKey::Phone => "phone",
        }
    }

    pub const fn godot_name(self) -> &'static str {
        match self {
            ItemKey::Mag => "magnifying glass",
            ItemKey::Saw => "handsaw",
            ItemKey::Beer => "beer",
            ItemKey::Cuff => "handcuffs",
            ItemKey::Cig => "cigarettes",
            ItemKey::Inv => "inverter",
            ItemKey::Adrenaline => "adrenaline",
            ItemKey::Med => "expired medicine",
            ItemKey::Phone => "burner phone",
        }
    }

    pub fn from_godot_name(s: &str) -> Option<ItemKey> {
        match s.trim().to_ascii_lowercase().as_str() {
            "magnifying glass" | "mag" => Some(ItemKey::Mag),
            "handsaw" | "saw" => Some(ItemKey::Saw),
            "beer" => Some(ItemKey::Beer),
            "handcuffs" | "cuff" => Some(ItemKey::Cuff),
            "cigarettes" | "cig" => Some(ItemKey::Cig),
            "inverter" | "inv" => Some(ItemKey::Inv),
            "adrenaline" | "adr" => Some(ItemKey::Adrenaline),
            "expired medicine" | "med" => Some(ItemKey::Med),
            "burner phone" | "phone" => Some(ItemKey::Phone),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ItemCounts(pub [u8; NUM_ITEMS]);

#[allow(dead_code)]
impl ItemCounts {
    pub const fn empty() -> Self {
        Self([0; NUM_ITEMS])
    }

    #[inline]
    pub const fn get(&self, key: ItemKey) -> u8 {
        self.0[key.index()]
    }

    #[inline]
    pub fn set(&mut self, key: ItemKey, count: u8) {
        self.0[key.index()] = count;
    }

    #[inline]
    pub fn inc(&mut self, key: ItemKey) {
        self.0[key.index()] = self.0[key.index()].saturating_add(1);
    }

    #[inline]
    pub fn dec(&mut self, key: ItemKey) {
        self.0[key.index()] = self.0[key.index()].saturating_sub(1);
    }

    pub fn total(&self) -> u8 {
        self.0.iter().copied().sum()
    }
}

/// Human player's private slot-0 knowledge inside MIN search nodes (never visible to Dealer).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SlotKnowledge {
    #[default]
    Unknown = 0,
    Live = 1,
    Blank = 2,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TurnOwner {
    #[default]
    Dealer = 0,
    Player = 1,
}

impl TurnOwner {
    #[inline]
    pub const fn opponent(self) -> Self {
        match self {
            TurnOwner::Dealer => TurnOwner::Player,
            TurnOwner::Player => TurnOwner::Dealer,
        }
    }
}

/// Stack-allocated Copy state for Endless Mode Adversarial Expectiminimax.
/// - `known[i]`: 0 = unknown, 1 = live, 2 = blank — STRICTLY Dealer's legally observed knowledge only.
/// - `opp_slot0`: Human's private slot-0 read from Magnifying Glass inside MIN subtrees.
/// - `dealer_cuff` / `player_cuff`: 0 = free, 1 = cuffed (next turn skipped), 2 = cooldown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GameState {
    pub max_hp: u8,
    pub dealer_hp: u8,
    pub player_hp: u8,
    pub live: u8,
    pub blank: u8,
    pub known: [u8; MAX_SHELLS],
    pub opp_slot0: SlotKnowledge,
    pub is_inverted: bool,
    pub is_sawed: bool,
    pub dealer_cuff: u8,
    pub player_cuff: u8,
    pub turn: TurnOwner,
    pub dealer_goes_first: bool,
    pub dealer_items: ItemCounts,
    pub player_items: ItemCounts,
}

impl GameState {
    #[inline]
    pub const fn total_shells(&self) -> usize {
        (self.live as usize) + (self.blank as usize)
    }

    #[inline]
    pub const fn actor_hp(&self, actor: TurnOwner) -> u8 {
        match actor {
            TurnOwner::Dealer => self.dealer_hp,
            TurnOwner::Player => self.player_hp,
        }
    }

    #[inline]
    pub const fn opponent_hp(&self, actor: TurnOwner) -> u8 {
        self.actor_hp(actor.opponent())
    }

    #[inline]
    pub const fn actor_items(&self, actor: TurnOwner) -> &ItemCounts {
        match actor {
            TurnOwner::Dealer => &self.dealer_items,
            TurnOwner::Player => &self.player_items,
        }
    }

    #[inline]
    pub fn actor_items_mut(&mut self, actor: TurnOwner) -> &mut ItemCounts {
        match actor {
            TurnOwner::Dealer => &mut self.dealer_items,
            TurnOwner::Player => &mut self.player_items,
        }
    }

    #[inline]
    pub const fn opponent_items(&self, actor: TurnOwner) -> &ItemCounts {
        self.actor_items(actor.opponent())
    }

    #[inline]
    pub fn opponent_items_mut(&mut self, actor: TurnOwner) -> &mut ItemCounts {
        self.actor_items_mut(actor.opponent())
    }

    #[inline]
    pub const fn opponent_cuff(&self, actor: TurnOwner) -> u8 {
        match actor {
            TurnOwner::Dealer => self.player_cuff,
            TurnOwner::Player => self.dealer_cuff,
        }
    }

    #[inline]
    pub fn set_opponent_cuff(&mut self, actor: TurnOwner, val: u8) {
        match actor {
            TurnOwner::Dealer => self.player_cuff = val,
            TurnOwner::Player => self.dealer_cuff = val,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShootTarget {
    Opponent,
    SelfTarget,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ActionKind {
    Shoot { target: ShootTarget },
    Item { item: ItemKey },
    Adrenaline { steal: ItemKey },
}

impl ActionKind {
    /// Short ASCII label for debug overlay (Dealer perspective).
    pub fn dealer_debug_label(self) -> String {
        match self {
            ActionKind::Shoot {
                target: ShootTarget::Opponent,
            } => "shoot:player".into(),
            ActionKind::Shoot {
                target: ShootTarget::SelfTarget,
            } => "shoot:self".into(),
            ActionKind::Item { item } => format!("use:{}", item.short_en()),
            ActionKind::Adrenaline { steal } => format!("steal:{}", steal.short_en()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action {
    pub kind: ActionKind,
    pub label: String,
    pub stochastic: bool,
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct RankedAction {
    pub action: Action,
    pub ev: f64,
    pub truncated: bool,
    pub nodes_used: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalKind {
    DealerWin,
    DealerLoss,
    Reload,
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct SolveResult {
    pub terminal: Option<TerminalKind>,
    pub dealer_win_prob: f64,
    pub ms: f64,
    pub nodes_visited: usize,
    pub depth_reached: u8,
    pub threads_used: usize,
    pub truncated: bool,
    pub slot0_live_prob: f64,
    pub ranked: Vec<RankedAction>,
}
