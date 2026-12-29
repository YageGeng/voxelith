//! Conditions that decide whether a key binding applies.
use std::str::FromStr;

use bevy::{
    ecs::system::SystemParam, input_focus::InputFocus, prelude::*,
    text::EditableText,
};
use serde::{Deserialize, de::IntoDeserializer};
use voxelith_core::GameMode;

use crate::{
    ClientInventory, ClientState, InventoryScreen, MenuScreen, Motion, Paused,
    map::MarkEditor, vitals::LocalVitals,
};

/// One state of the game that a binding can require or exclude.
///
/// `World`, `Inventory`, `Sign` and `Menu` never hold together, so they name who owns the input.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Fact {
    /// The living player controls the world, with no page or container open.
    World,
    /// The inventory, a chest or the shapes of a blank are open.
    Inventory,
    /// The player is writing on a sign.
    Sign,
    /// A menu page is open, including the pause page.
    Menu,
    /// That page is the handbook.
    Handbook,
    /// That page is the map, with nothing over it that takes letters.
    Map,
    /// The open container is a chest.
    Chest,
    /// The pointer is over an inventory cell.
    Slot,
    /// The pointer holds a stack.
    Carrying,
    Dead,
    Flying,
    Creative,
    /// A text field takes the letters.
    Typing,
    /// An input method is composing text in a field.
    Composing,
}

/// Facts sampled from live input, including the slot under the pointer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Facts(u16);

impl Facts {
    /// Record whether one fact holds.
    pub(crate) fn set(&mut self, fact: Fact, holds: bool) {
        let bit = 1 << fact as u16;
        if holds {
            self.0 |= bit;
        } else {
            self.0 &= !bit;
        }
    }

    /// Look up one fact.
    pub(crate) fn has(self, fact: Fact) -> bool {
        self.0 & (1 << fact as u16) != 0
    }
}

/// A boolean expression over facts, such as `inventory && !carrying`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Condition {
    Fact(Fact),
    Not(Box<Self>),
    All(Box<Self>, Box<Self>),
    Any(Box<Self>, Box<Self>),
}

impl Condition {
    /// Evaluate the expression against the current facts.
    pub(crate) fn holds(&self, facts: Facts) -> bool {
        match self {
            Self::Fact(fact) => facts.has(*fact),
            Self::Not(inner) => !inner.holds(facts),
            Self::All(a, b) => a.holds(facts) && b.holds(facts),
            Self::Any(a, b) => a.holds(facts) || b.holds(facts),
        }
    }
}

impl FromStr for Condition {
    type Err = String;

    /// Parse `!`, `&&`, `||` and parentheses, where `&&` binds tighter than `||`.
    fn from_str(source: &str) -> Result<Self, String> {
        let mut parser = Parser(source);
        let condition = parser.any()?;
        if parser.0.trim().is_empty() {
            Ok(condition)
        } else {
            Err(format!("unexpected `{}` in context", parser.0.trim()))
        }
    }
}

/// The part of a context expression that is still unread.
struct Parser<'a>(&'a str);

impl Parser<'_> {
    /// Consume an operator if it comes next.
    fn eat(&mut self, token: &str) -> bool {
        let rest = self.0.trim_start().strip_prefix(token);
        self.0 = rest.unwrap_or(self.0);
        rest.is_some()
    }

    /// Read alternatives, the loosest level.
    fn any(&mut self) -> Result<Condition, String> {
        let mut left = self.all()?;
        while self.eat("||") {
            left = Condition::Any(Box::new(left), Box::new(self.all()?));
        }
        Ok(left)
    }

    /// Read requirements that must hold together.
    fn all(&mut self) -> Result<Condition, String> {
        let mut left = self.unit()?;
        while self.eat("&&") {
            left = Condition::All(Box::new(left), Box::new(self.unit()?));
        }
        Ok(left)
    }

    /// Read one fact, negation or parenthesized expression.
    fn unit(&mut self) -> Result<Condition, String> {
        if self.eat("!") {
            return Ok(Condition::Not(Box::new(self.unit()?)));
        }
        if self.eat("(") {
            let inner = self.any()?;
            return if self.eat(")") {
                Ok(inner)
            } else {
                Err("missing `)` in context".into())
            };
        }
        let rest = self.0.trim_start();
        let end = rest
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .unwrap_or(rest.len());
        let (name, rest) = rest.split_at(end);
        self.0 = rest;
        Fact::deserialize(name.into_deserializer())
            .map(Condition::Fact)
            .map_err(|err: serde::de::value::Error| err.to_string())
    }
}

/// Everything a binding condition can depend on. Parts may be absent outside a session.
#[derive(SystemParam)]
pub(crate) struct Situation<'w, 's> {
    page: Option<Res<'w, State<MenuScreen>>>,
    client: Option<Res<'w, State<ClientState>>>,
    paused: Option<Res<'w, Paused>>,
    screen: Option<Res<'w, InventoryScreen>>,
    vitals: Option<Res<'w, LocalVitals>>,
    motion: Option<Res<'w, Motion>>,
    player: Option<Res<'w, ClientInventory>>,
    editors: Query<'w, 's, &'static EditableText>,
    focus: Option<Res<'w, InputFocus>>,
    /// The window over the map keeps every key for itself.
    marks: Query<'w, 's, (), With<MarkEditor>>,
}

impl From<Situation<'_, '_>> for Facts {
    /// Capture the facts once per frame, before any system reads its input.
    ///
    /// `Slot` changes within a frame, so only the open container adds it, to each event itself.
    fn from(now: Situation<'_, '_>) -> Self {
        let playing = now.client.is_some_and(|s| **s == ClientState::Playing);
        // Every page over a running world pauses it, and no other page can cover one.
        let menu = if playing {
            now.paused.is_some_and(|paused| paused.0)
        } else {
            now.page
                .as_ref()
                .is_some_and(|page| ***page != MenuScreen::None)
        };
        let page = now.page.map_or(MenuScreen::None, |page| **page);
        let map = page == MenuScreen::Map && now.marks.is_empty();
        let focused = now.focus.and_then(|focus| focus.get());
        let dead = now.vitals.is_some_and(|v| v.dead().is_some());
        let live = playing && !menu && !dead;
        // By this input sample, a JustClosed screen belongs to the preceding frame.
        let screen = now.screen.map_or(InventoryScreen::Closed, |s| *s);
        let sign = matches!(screen, InventoryScreen::Sign(_));
        let mut facts = Self::default();
        for (fact, holds) in [
            (Fact::World, live && !screen.is_open()),
            (Fact::Inventory, live && screen.is_open() && !sign),
            (Fact::Sign, live && sign),
            (Fact::Menu, menu),
            (Fact::Handbook, page == MenuScreen::Handbook),
            (Fact::Map, map),
            (
                Fact::Chest,
                matches!(screen, InventoryScreen::Chest | InventoryScreen::Pot),
            ),
            (Fact::Dead, dead),
            (Fact::Flying, now.motion.is_some_and(|m| m.is_flying())),
            (
                Fact::Carrying,
                now.player
                    .as_ref()
                    .is_some_and(|p| p.inventory.cursor.is_some()),
            ),
            (
                Fact::Creative,
                now.player.is_some_and(|p| p.mode == GameMode::Creative),
            ),
            (
                Fact::Typing,
                focused.is_some_and(|field| now.editors.contains(field)),
            ),
            (
                Fact::Composing,
                now.editors.iter().any(EditableText::is_composing),
            ),
        ] {
            facts.set(fact, holds);
        }
        facts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Check precedence, nesting and negation against every relevant combination.
    #[test]
    fn conditions_follow_boolean_precedence() {
        for bits in 0..8_u8 {
            let [world, slot, carrying] = [1, 2, 4].map(|b| bits & b != 0);
            let mut facts = Facts::default();
            facts.set(Fact::World, world);
            facts.set(Fact::Slot, slot);
            facts.set(Fact::Carrying, carrying);
            for (source, expected) in [
                ("world || slot && carrying", world || slot && carrying),
                ("(world||slot)&&carrying", (world || slot) && carrying),
                ("!world && !(slot || carrying)", bits == 0),
                (" ! ! slot ", slot),
            ] {
                let condition = Condition::from_str(source).unwrap();
                assert_eq!(condition.holds(facts), expected, "{source}");
            }
        }
    }

    /// Mistakes are reported instead of silently matching everything.
    #[test]
    fn malformed_conditions_are_rejected() {
        for source in ["", "wrold", "world &&", "(world", "world slot", "!"] {
            Condition::from_str(source).expect_err(source);
        }
    }
}
