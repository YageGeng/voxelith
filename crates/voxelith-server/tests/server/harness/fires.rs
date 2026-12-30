//! Fire pits, pots and kilns.
use std::time::Duration;

use bevy::prelude::*;
use voxelith_climate::{ClimateClock, GameTime};
use voxelith_core::{
    BlockId, BlockPos, ClickButton, Coals, FireState, FoodDef,
    HeldSlot::Hotbar, InventoryAction, ItemStack, Meal, PitTop, Pot, SEA_LEVEL,
    SlotRef, WORLD_HEIGHT,
};
use voxelith_protocol::{ColumnClimate, Hold, HoldUse};

use super::Harness;

impl Harness {
    pub const PIT: [IVec3; 5] =
        [IVec3::NEG_Y, IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];

    /// The hand and the block of every step, from the raw piece to the fire.
    pub const STEPS: [(&str, u16, &str); 4] = [
        ("base:dry-grass", 8, "base:kiln-grass"),
        ("base:stick", 8, "base:kiln-sticks"),
        ("base:log-birch", 4, "base:kiln-logs"),
        ("base:torch", 1, "base:kiln-lit"),
    ];

    /// Put a raw piece into a pit of stone, with a roof high above against the rain.
    pub fn dig_in(&mut self, pos: BlockPos, raw: &str) {
        let granite = self.id("base:granite");
        for side in Self::PIT {
            self.stamp(BlockPos(pos.0 + side), granite);
        }
        self.stamp(BlockPos(pos.0 + 3 * IVec3::Y), granite);
        self.stamp(BlockPos(pos.0 + IVec3::Y), BlockId::AIR);
        self.stamp(pos, self.id(raw));
    }

    /// Read the time that a finished kiln needs, and the logs that it still contains.
    pub fn kiln(&self, pos: BlockPos) -> (f32, Option<ItemStack>) {
        let fire = self.layer(pos).fires.get(&pos.local());
        let Some(&FireState::Kiln { hours_left, logs }) = fire else {
            unreachable!("no kiln but {fire:?} at {pos:?}")
        };
        (hours_left, logs)
    }

    /// Shorten the time that is left, because eight hours take sixteen minutes.
    pub fn hurry(&mut self, pos: BlockPos, hours_left: f32) {
        let fire = FireState::Kiln {
            hours_left,
            logs: None,
        };
        self.layer_mut(pos).fires.insert(pos.local(), fire);
    }

    /// Shift-click the first hotbar slot into the open pot.
    pub const FILL: InventoryAction = InventoryAction::Click {
        slot: SlotRef::Hotbar(0),
        button: ClickButton::Left,
        shift: true,
    };

    /// Take a whole slot of the open pot with the cursor.
    pub const GRAB: InventoryAction = InventoryAction::Click {
        slot: SlotRef::Chest(0),
        button: ClickButton::Left,
        shift: false,
    };

    /// Put a pot over the fuel of a pit, whatever stood there before.
    pub fn cook(&mut self, pos: BlockPos, fuel_hours: f32, pot: Pot) {
        let top = Some(PitTop::Pot(pot));
        self.set_pit(
            pos,
            FireState::Pit(Coals {
                ash: 0.,
                fuel_hours,
                top,
            }),
        );
    }

    /// Make a stew of carrots and boletes with some portions.
    pub fn stew(&self, count: u16) -> ItemStack {
        let Pot::Raw { slots, .. } = self
            .raw([("carrot", count), ("bolete", count), ("", 0), ("", 0)], 0.)
        else {
            unreachable!()
        };
        self.content.meals.mix(&slots, &self.content).expect("stew")
    }

    /// Look at what stands over the fuel of a pit.
    pub fn top(&self, pos: BlockPos) -> Option<PitTop> {
        self.layer(pos).fires.get(&pos.local())?.top().copied()
    }

    /// Look into the pot.
    pub fn kettle(&self, pos: BlockPos) -> Pot {
        match self.top(pos) {
            Some(PitTop::Pot(pot)) => pot,
            other => unreachable!("no pot but {other:?} at {pos:?}"),
        }
    }

    /// Name what is in some portions of a stew.
    pub fn meal(&self, portions: u8) -> Option<Meal> {
        let meal = self.stew(1).meal;
        meal.map(|meal| Meal { portions, ..meal })
    }

    /// Bite into the first stack of the hotbar for as long as one piece takes.
    pub fn dine(&mut self) {
        let hold = Hold {
            slot: Hotbar(0),
            target: None,
            press: 1,
        };
        self.send(0, HoldUse::Start(hold));
        self.pump(1 + Self::ticks(FoodDef::BITE_DURATION));
        self.send(0, HoldUse::Release);
        self.pump(2);
    }

    /// Select a deterministic wet interval using the exact fields sent to a client.
    pub fn wet_scene(snow: bool) -> (Self, BlockPos, BlockPos, BlockPos) {
        let h = Self::connected(1);
        let mut cell = h.spawn.floor().as_ivec3();
        cell.y = if snow {
            WORLD_HEIGHT - 6
        } else {
            SEA_LEVEL + 4
        };
        let exposed = BlockPos(cell);
        let sheltered = BlockPos(cell + IVec3::X);
        let torch = BlockPos(cell + IVec3::Z);
        let generator = h.generator();
        let clock = ClimateClock::new(generator.climate_seed(), default());
        let sites = [exposed, sheltered, torch].map(|p| {
            let col = p.column();
            (
                p,
                ColumnClimate::from((col, &generator.column_climate(col))),
            )
        });
        let now = (0..2592)
            .map(f64::from)
            .find(|&start| {
                sites.iter().all(|(p, grid)| {
                    // Find a wet interval on the same decoded grid as both peers.
                    (0..=10).all(|minute| {
                        let time = GameTime {
                            total_hours: start + f64::from(minute) / 60.,
                        };
                        let weather =
                            grid.weather_at(*p, &clock.instant(&time));
                        weather.precipitation > 0.05
                            && weather.is_snow() == snow
                    })
                })
            })
            .expect("wet interval");
        for (p, _) in sites {
            // Clear the whole shaft, including any tree canopy in a higher layer.
            for layer in voxelith_core::ChunkPos::column_layers(p.column())
                .filter(|layer| layer.0.y > p.chunk().0.y)
            {
                h.seed_cell(layer.origin(), "core:air", None, now);
            }
            h.seed_cell(BlockPos(p.0 - IVec3::Y), "base:planks", None, now);
        }
        for pos in [exposed, sheltered] {
            h.seed_cell(pos, "base:fire-pit-lit", Some(h.raw_pit(3.)), now);
        }
        h.seed_cell(
            BlockPos(sheltered.0 + 3 * IVec3::Y),
            "base:planks",
            None,
            now,
        );
        h.seed_cell(
            torch,
            "base:torch",
            Some(FireState::Torch { hours_left: 48. }),
            now,
        );
        let mut h = h.reopen_at(now);
        h.pump(Self::ticks(Duration::from_secs(2)) + 1);
        (h, exposed, sheltered, torch)
    }

    /// Start the targeted action on the first hotbar slot.
    pub fn drill(&mut self, pos: BlockPos) {
        self.send(
            0,
            HoldUse::Start(Hold {
                slot: Hotbar(0),
                target: Some(pos),
                press: 1,
            }),
        );
    }

    /// Fill the slots of a pot in order, where an empty name leaves one free.
    pub fn raw(&self, slots: [(&str, u16); 4], cooked_hours: f64) -> Pot {
        let stack = |(code, count): (&str, u16)| {
            (count > 0).then(|| self.stack(&format!("base:{code}"), count))
        };
        Pot::Raw {
            slots: slots.map(stack),
            cooked_hours: Some(cooked_hours),
        }
    }
}
