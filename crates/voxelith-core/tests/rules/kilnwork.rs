//! Fire whole loads in a walled kiln, and beat ingots into plates.
use std::collections::HashMap;

use glam::IVec3;
use voxelith_core::{
    BlockId, BlockPos, Chamber, Chunk, Coal, Content, Dome, DomeAction,
    DomeDef, DomeStop, DomeView, FireContent, FireState, ItemStack, KilnStep,
    Lighter, LocalIndex, MasonryFlaw, Wall,
};

use super::Shipped;

/// The shipped pack with short names for what stands in and around a kiln.
struct Yard(Content);

impl Yard {
    /// Load the pack once.
    fn load() -> Self {
        Self(Shipped::content())
    }

    /// Make a new stack.
    fn stack(&self, code: &str, count: u16) -> ItemStack {
        let item = self.0.items.id(&format!("base:{code}")).expect(code);
        ItemStack::fresh(item, count, &self.0).expect(code)
    }

    /// Look up a block.
    fn block(&self, code: &str) -> BlockId {
        self.0.blocks.id(&format!("base:{code}")).expect(code)
    }

    /// Resolve the fires and the kiln among them.
    fn fires(&self) -> (FireContent, DomeDef) {
        let fires = self.0.fire.expect("shipped fires");
        (fires, fires.dome.expect("a kiln"))
    }

    /// Look up what a piece of coal is good for.
    fn coal(&self, code: &str) -> Coal {
        let item = self.stack(code, 1).item;
        self.0.items.def(item).expect(code).coal.expect(code)
    }

    /// Burn a kiln for some hours in equal steps.
    fn burn(&self, inside: Dome, hours: f32, steps: u16) -> Dome {
        let mut state = FireState::Dome(inside);
        for _ in 0..steps {
            state.burn(hours / f32::from(steps), &self.0);
        }
        match state {
            FireState::Dome(inside) => inside,
            _ => unreachable!(),
        }
    }

    /// Build a whole kiln of plain bricks around a hearth, with its door on one side.
    fn house(
        &self,
        hearth: BlockPos,
        side: IVec3,
    ) -> HashMap<BlockPos, BlockId> {
        let (_, def) = self.fires();
        let mut land = HashMap::from([(hearth, def.cold)]);
        for at in DomeDef::walls_around(hearth) {
            land.insert(at, self.block("bricks"));
        }
        for at in DomeDef::chamber_around(hearth) {
            land.insert(at, BlockId::AIR);
        }
        let facing = match (side.x, side.z) {
            (1, _) => "-east",
            (-1, _) => "-west",
            (_, 1) => "-south",
            _ => "",
        };
        let door = BlockPos(hearth.0 + side * 2);
        for (y, half) in [(0, ""), (1, "-upper")] {
            let half = self.block(&format!("furnace-door{half}{facing}"));
            land.insert(BlockPos(door.0 + IVec3::Y * y), half);
        }
        land
    }
}

/// A kiln is round, two cells high and has a roof. Every single brick counts, wherever the door
/// is, and what is out of sight stays open.
#[test]
fn a_kiln_needs_every_brick() {
    let yard = Yard::load();
    let (_, def) = yard.fires();
    let blocks = &yard.0.blocks;
    let hearth = BlockPos(IVec3::new(3, 70, -5));
    for side in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
        let mut land = yard.house(hearth, side);
        let look = |land: &HashMap<BlockPos, BlockId>| {
            def.flaw(hearth, blocks, |at| land.get(&at).copied())
        };
        assert_eq!(look(&land), Some(Ok(())), "{side}");
        let bricks: Vec<_> = DomeDef::walls_around(hearth)
            .filter(|at| Wall::of(&def.walls, land[at]).is_some())
            .collect();
        assert_eq!(bricks.len(), 31);
        assert_eq!(DomeDef::chamber_around(hearth).count(), 17);
        for &at in &bricks {
            let whole = land.insert(at, yard.block("bricks-cracked"));
            let flaw = MasonryFlaw::Wall(at.0 - hearth.0);
            assert_eq!(look(&land), Some(Err(flaw)));
            // The best bricks go with plain ones.
            land.insert(at, yard.block("refractory-bricks-3"));
            assert_eq!(look(&land), Some(Ok(())));
            land.remove(&at);
            assert_eq!(look(&land), None);
            land.insert(at, whole.unwrap());
        }
        land.insert(BlockPos(hearth.0 + side * 2), BlockId::AIR);
        assert_eq!(look(&land), Some(Err(MasonryFlaw::Door)));
        // Whoever changes any of it finds the kiln again.
        let mut parts = bricks.iter().chain([&hearth]);
        assert!(
            parts.all(|&at| {
                DomeDef::hearths_around(at).any(|it| it == hearth)
            })
        );
    }
}

/// Stacks carry each other, and the hearth carries whatever goes on top of it.
#[test]
fn a_hearth_carries_its_load() {
    let yard = Yard::load();
    let blocks = &yard.0.blocks;
    let stands = |raw: &str, below: &str| {
        blocks.is_attached(yard.block(raw), yard.block(below).into(), None)
    };
    for raw in [
        "brick-stack-raw",
        "tile-stack-raw",
        "glass-batch",
        "bowl-raw",
    ] {
        for hearth in ["kiln-hearth", "kiln-hearth-lit"] {
            assert!(stands(raw, hearth), "{raw} on {hearth}");
        }
    }
    for stack in ["brick-stack", "tile-stack", "refractory-stack-1"] {
        assert!(stands(&format!("{stack}-raw"), &format!("{stack}-raw")));
        assert!(stands(stack, stack));
    }
    // Trays and heaps have no level top.
    assert!(!stands("glass-batch", "glass-batch"));
    assert!(!stands("limestone-heap", "brick-stack-raw"));
}

/// Clicks follow one rule on both ends of a session.
#[test]
fn hands_follow_one_rule_at_the_hearth() {
    let yard = Yard::load();
    let (fires, def) = yard.fires();
    let cold = Dome::builder().build();
    let coal = yard.coal("coal");
    let mut stoked = cold;
    stoked.stoke(&def, coal, 5);
    assert_eq!((stoked.fuel_hours, stoked.heat), (10., 1200));
    let mut full = cold;
    full.stoke(&def, coal, 15);
    let mut pending = stoked;
    pending.fired = Some(1200);
    let ready = Chamber::builder().ready(3).build();
    let cool = Chamber::builder().cool(2).needs(Some(1300)).build();
    let empty = Chamber::builder().build();
    let wall = MasonryFlaw::Wall(IVec3::new(2, 0, 1));
    let light = Ok(DomeAction::Light(Lighter::Torch));
    for (inside, chamber, flaw, held, expected) in [
        (cold, ready, None, ("coal", 4), {
            Some(Ok(DomeAction::AddFuel(4, coal)))
        }),
        // Fuel goes in before the walls stand as well.
        (cold, empty, Some(wall), ("coal", 64), {
            Some(Ok(DomeAction::AddFuel(15, coal)))
        }),
        (full, ready, None, ("coal", 1), Some(Err(DomeStop::Stoked))),
        (
            cold,
            ready,
            None,
            ("firewood", 4),
            Some(Err(DomeStop::Wood)),
        ),
        (cold, ready, None, ("stone", 4), None),
        (cold, ready, None, ("torch", 1), Some(Err(DomeStop::Fuel))),
        (stoked, ready, None, ("torch", 1), Some(light)),
        // Somebody has to reach in with the torch.
        (
            stoked,
            ready,
            Some(MasonryFlaw::Ajar),
            ("torch", 1),
            Some(light),
        ),
        (stoked, ready, Some(wall), ("torch", 1), {
            Some(Err(DomeStop::Flaw(wall)))
        }),
        (
            stoked,
            empty,
            None,
            ("torch", 1),
            Some(Err(DomeStop::Empty)),
        ),
        (
            stoked,
            cool,
            None,
            ("torch", 1),
            Some(Err(DomeStop::Cool(1300))),
        ),
        (
            pending,
            ready,
            None,
            ("torch", 1),
            Some(Err(DomeStop::Waiting)),
        ),
        // What is out of sight is nothing to mend, even if that is why it waits.
        (
            pending,
            ready,
            Some(MasonryFlaw::Unknown),
            ("torch", 1),
            Some(Err(DomeStop::Waiting)),
        ),
    ] {
        let view = DomeView::builder()
            .lit(false)
            .inside(&inside)
            .chamber(chamber)
            .flaw(flaw)
            .build();
        let held = yard.stack(held.0, held.1);
        let action = fires.work_dome(view, Some(&held), &yard.0);
        assert_eq!(action, expected, "{held:?}");
    }
}

/// The coolest coal of a firing sets its heat. Only a dead hearth forgets it, and then a hotter
/// fire has to begin anew.
#[test]
fn the_coolest_coal_counts() {
    let yard = Yard::load();
    let (_, def) = yard.fires();
    let [lignite, coal, charcoal] =
        ["lignite", "coal", "charcoal"].map(|code| yard.coal(code));
    let mut inside = Dome::builder().build();
    inside.stoke(&def, charcoal, 2);
    assert_eq!(inside.heat, 1300);
    inside.stoke(&def, coal, 1);
    inside.stoke(&def, charcoal, 1);
    assert_eq!(inside.heat, 1200);
    let mut dead = inside;
    (dead.fuel_hours, dead.baked) = (0., 6.);
    // A better fire does not finish what a worse one has begun.
    let mut better = dead;
    better.stoke(&def, charcoal, 1);
    assert_eq!((better.heat, better.baked), (1300, 0.));
    for (coal, heat) in [(coal, 1200), (lignite, 1100)] {
        let mut same = dead;
        same.stoke(&def, coal, 1);
        assert_eq!((same.heat, same.baked), (heat, 6.));
    }
}

/// A firing takes as long in one step as in many. It ends with the fuel, waits without whole
/// walls, and the next one waits until somebody has unloaded the last.
#[test]
fn steps_change_nothing_about_a_firing() {
    let yard = Yard::load();
    let begun = Dome::builder()
        .fuel_hours(30.)
        .heat(1200)
        .whole(true)
        .loaded(true)
        .build();
    for steps in [1, 7, 1000] {
        let half = yard.burn(begun, 6., steps);
        assert!((half.baked - 6.).abs() < 1e-3, "{half:?}");
        let done = yard.burn(begun, 10.01, steps);
        assert_eq!((done.fired, done.loaded), (Some(1200), false), "{steps}");
        assert!((done.fuel_hours - 19.99).abs() < 1e-3);
        let later = yard.burn(done, 9., steps);
        assert_eq!((later.fired, later.baked), (Some(1200), 0.));
    }
    // A replica waits for the next minute, but not when somebody has taken a piece out.
    let [mut old, mut later] = [begun; 2];
    (old.baked, later.baked) = (5., 5.01);
    assert_eq!(later.steadied(&old), old);
    assert_eq!(begun.steadied(&old), begun);
    let mut short = begun;
    short.fuel_hours = 4.;
    let out = yard.burn(short, 9., 90);
    assert!(out.fired.is_none() && (out.baked - 4.).abs() < 1e-3);
    let [mut broken, mut empty] = [begun; 2];
    broken.whole = false;
    empty.loaded = false;
    for idle in [broken, empty] {
        let after = yard.burn(idle, 5., 5);
        assert!(after.baked == 0. && after.fuel_hours < 25.1);
    }
}

/// The hearth keeps everything in a save, also on the way from one look to the other.
#[test]
fn a_hearth_outlasts_a_save() {
    let yard = Yard::load();
    let (fires, def) = yard.fires();
    let mut chunk = Chunk::uniform(BlockId::AIR);
    let index = LocalIndex(77);
    fires.replace(&mut chunk, index, def.cold);
    let inside = Dome::builder()
        .fuel_hours(20.)
        .heat(1300)
        .baked(4.)
        .whole(true)
        .loaded(true)
        .build();
    chunk.fires.insert(index, FireState::Dome(inside));
    assert!(fires.replace(&mut chunk, index, def.lit).is_empty());
    let bytes = chunk.to_saved_bytes(&yard.0);
    let mut back = Chunk::from_saved_bytes(&bytes, &yard.0).unwrap();
    assert_eq!(back.fires, chunk.fires);
    fires.on_load(&mut back, 30., &yard.0, |_, _, _| false);
    assert_eq!(back.cell(index).block, def.cold);
    let Some(FireState::Dome(after)) = back.fires.get(&index) else {
        panic!("a hearth");
    };
    assert_eq!((after.fired, after.fuel_hours), (Some(1300), 0.));
}

/// Clay needs no more than a pit. For everything else the pit sends people to the kiln.
#[test]
fn pits_are_too_cool_for_glass() {
    let yard = Yard::load();
    let kiln = yard.0.kiln.as_ref().unwrap();
    let blocks = &yard.0.blocks;
    let pit = |raw: &str| {
        let raw = yard.block(raw);
        kiln.step(BlockPos(IVec3::ZERO), blocks, |at| {
            let ground = yard.block("granite");
            Some(if at.0 == IVec3::ZERO { raw } else { ground }.into())
        })
    };
    let grass = KilnStep::Cover(kiln.stages[0]);
    for (raw, expected) in [
        ("brick-stack-raw", grass),
        ("tile-stack-raw", grass),
        ("refractory-stack-1-raw", grass),
        ("limestone-heap", KilnStep::Dome(1000)),
        ("glass-batch", KilnStep::Dome(1200)),
        ("cement-meal", KilnStep::Dome(1300)),
    ] {
        assert_eq!(pit(raw), Some(expected), "{raw}");
    }
    // Every coal is hot enough for something, and only two for cement.
    let hot = |code: &str| yard.coal(code).embers.burns;
    assert!(
        ["lignite", "coal", "anthracite"]
            .iter()
            .all(|it| hot(it) < 1300)
    );
    assert!(hot("lignite") >= 1000 && hot("coal") >= 1200);
    assert!(hot("charcoal") >= 1300 && hot("coke") >= 1300);
}

/// Paved roads are faster than bare ground, also in a jump, and nothing else is.
#[test]
fn roads_carry_faster() {
    let yard = Yard::load();
    let road = yard.block("pavement");
    let over = |ground: BlockId, height: f64| {
        let feet = glam::DVec3::new(0.5, 64. + height, 0.5);
        yard.0.blocks.footing(feet, |at| {
            Some(if at.0.y < 64 { ground } else { BlockId::AIR })
        })
    };
    for height in [0., 0.6, 1.25] {
        assert!((over(road, height) - 1.3).abs() < 1e-6, "{height}");
        assert_eq!(over(yard.block("granite"), height), 1.);
    }
    assert_eq!(over(road, 4.), 1.);
    let paved = yard.0.blocks.iter().filter(|(_, def)| def.pace > 1.);
    assert_eq!(paved.count(), 1);
}
