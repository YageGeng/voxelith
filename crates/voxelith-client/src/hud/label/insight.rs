//! Look up what only the HUD wants to know about the block under the crosshair.
use std::time::Duration;

use bevy::{ecs::system::SystemParam, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_core::{
    Barrel, BlockId, BlockPos, Charring, Climate, Conveyor, Firmness, Hot,
    ItemId, ItemStack, Meadow, Outlet, Regrowth, Smoulder, Tub,
};
use voxelith_protocol::{FarmView, FirePit};

use super::{
    barrel::BarrelNews,
    metal::{KilnNews, MouldNews},
    retort::Dip,
};
use crate::{
    ClientContent, ClientInventory,
    barrels::Barrels,
    casts::Casts,
    chunks::{Farms, Tended, TerrainQuery},
    climate::{ClientClimate, ClientClock},
    fires::Pits,
    interaction::Aim,
    rooms::{Keeping, Larder},
    shafts::{Drivetrain, ShaftNews},
};

/// What the place and the hour do to the aimed block, as far as the client knows yet.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
#[expect(
    clippy::large_enum_variant,
    reason = "there is one of them at a time, for what the crosshair is on"
)]
pub(in crate::hud) enum Insight {
    #[default]
    None,
    /// How a cutting likes the place, and the days until that shows.
    Cutting { climate: Climate, days: u32 },
    /// The days until a station is done with what is in there.
    Days(u32),
    /// How long food keeps in a container.
    Keeping(Keeping),
    /// The barrel below a press, if there is one.
    Tub(Option<Tub>),
    /// The container that a hopper fills, if its way leads to any.
    Outlet(Option<BlockId>),
    /// What the bees find around their hive.
    Meadow(Meadow),
    /// How long a kiln still burns.
    Fire(FirePit),
    /// The rounded temperature of the blooms in a furnace.
    Blooms(u16),
    /// What water does to the steel in the hand.
    Dip(Dip),
    /// How a pile of firewood gets on, and where its kiln leaks.
    Kiln(KilnNews),
    /// How a barrel gets on.
    Barrel(BarrelNews),
    /// How the metal in a mould gets on.
    Mould(MouldNews),
    /// The record of the soil.
    Farm(FarmView),
    /// How a shaft, a windmill or a machine turns.
    Shaft(ShaftNews),
    /// The rounded temperature of the metal on an anvil, and the seconds for which a hammer
    /// still moves it.
    Heat { degrees: u16, seconds: u16 },
}

/// The land around one hive or kiln, which takes a while to look over.
#[derive(Clone, Copy, TypedBuilder)]
pub(super) struct Lookout {
    pos: BlockPos,
    block: BlockId,
    /// When to look again.
    until: Duration,
    #[builder(default)]
    seen: Option<Insight>,
}

/// Everything that decides how a block fares.
#[derive(SystemParam)]
pub(in crate::hud) struct Surroundings<'w, 's> {
    content: Res<'w, ClientContent>,
    clock: Res<'w, ClientClock>,
    climate: Res<'w, ClientClimate>,
    tended: Res<'w, Tended>,
    farms: Res<'w, Farms>,
    casts: Res<'w, Casts>,
    barrels: Res<'w, Barrels>,
    larder: Larder<'w>,
    terrain: TerrainQuery<'w>,
    pits: Pits<'w, 's>,
    train: Drivetrain<'w, 's>,
    time: Res<'w, Time>,
    player: Res<'w, ClientInventory>,
    lookout: Local<'s, Option<Lookout>>,
}

impl Surroundings<'_, '_> {
    /// How long the land around a hive or a kiln counts as looked over. Its label may lag that much.
    const LOOKOUT: Duration = Duration::from_millis(500);

    /// Count the days until a plant or a filled bin is due.
    fn days_left(&self, pos: BlockPos, growth: Regrowth) -> Option<u32> {
        let planted = *self.tended.get(pos)?;
        let left = growth.due(pos, planted) - self.clock.now().total_hours;
        Some(voxelith_core::days_left(left))
    }

    /// Foretell what becomes of a cutting or a filled bin by the rules of the server.
    fn growth(&self, pos: BlockPos, block: BlockId) -> Option<Insight> {
        let blocks = &self.content.0.blocks;
        let growth = blocks.def(block)?.timed()?;
        let days = self.days_left(pos, growth)?;
        if !growth.is_cutting() {
            return Some(Insight::Days(days));
        }
        let (mean, rain) = self.climate.annual_at(pos)?;
        let climate = growth.climate(blocks, mean, rain);
        Some(Insight::Cutting { climate, days })
    }

    /// Look for the barrel below a station that makes something liquid.
    fn tub(&self, pos: BlockPos, block: BlockId) -> Option<Insight> {
        let content = &self.content.0;
        let mut works = content.processing.at(block);
        works.any(|it| it.is_wet(&content.items)).then(|| {
            Insight::Tub(self.barrels.below(pos, &self.terrain, content))
        })
    }

    /// Look around a hive or a kiln, but at the same one only every now and then.
    fn look_over(
        &mut self,
        pos: BlockPos,
        block: BlockId,
        look: impl FnOnce(&mut Self) -> Option<Insight>,
    ) -> Option<Insight> {
        let now = self.time.elapsed();
        let known = self.lookout.filter(|known| {
            (known.pos, known.block) == (pos, block) && now < known.until
        });
        if let Some(known) = known {
            return known.seen;
        }
        let seen = look(self);
        let lookout = Lookout::builder().pos(pos).block(block).seen(seen);
        *self.lookout = Some(lookout.until(now + Self::LOOKOUT).build());
        seen
    }

    /// Count what the bees find around their hive.
    fn meadow(&mut self, pos: BlockPos, block: BlockId) -> Option<Insight> {
        let bees = self.content.0.bees.as_ref()?;
        // A wild nest only warns of its stings.
        if block == bees.wild {
            return None;
        }
        self.look_over(pos, block, |this| {
            let bees = this.content.0.bees.as_ref()?;
            let meadow = bees.survey(pos, |at| this.terrain.layer(at));
            meadow.map(Insight::Meadow)
        })
    }

    /// Tell how a pile gets on. Only around a burning one there is anything to look over.
    fn pile(&mut self, pos: BlockPos, block: BlockId) -> Option<KilnNews> {
        let charring = self.content.0.fire?.charring?;
        let news = KilnNews::builder().pos(pos).block(block);
        if block != charring.lit {
            return Some(news.unknown(false).hollow(false).build());
        }
        let seen = self.look_over(pos, block, |this| this.kiln(pos, block));
        let Some(Insight::Kiln(news)) = seen else {
            return None;
        };
        // The clock of the server moves on by the second, which nobody wants to read.
        let pile = self.pits.at(pos).and_then(|pit| pit.pile);
        let pile = pile.map(|pile| Smoulder { at: 0, ..pile });
        Some(KilnNews { pile, ..news })
    }

    /// Follow the burning piles of a kiln around by the rule of the server.
    fn kiln(&mut self, pos: BlockPos, block: BlockId) -> Option<Insight> {
        let content = &self.content.0;
        let charring = content.fire?.charring?;
        let piles = Charring::joined(pos, Charring::JOINED, |at| {
            let other = self.terrain.cell(at);
            other.is_some_and(|other| other.block == charring.lit)
        });
        let terrain = &self.terrain;
        let larder = &mut self.larder;
        let cover = charring.cover(
            &piles,
            &content.blocks,
            |at| terrain.cell(at),
            |at| larder.survey(at),
        );
        Some(Insight::Kiln(
            KilnNews::builder()
                .pos(pos)
                .block(block)
                .flaw(cover.flaw)
                .unknown(cover.unknown)
                .hollow(cover.hollow.contains(&pos))
                .build(),
        ))
    }

    /// Look into a mould, and foretell when its metal is hard.
    #[expect(
        clippy::cast_sign_loss,
        reason = "temperatures and times are never negative"
    )]
    fn mould(&self, pos: BlockPos, block: BlockId) -> Option<MouldNews> {
        let content = &self.content.0;
        let casting = content.castings.get(block)?;
        let cast = self.casts.at(pos, casting);
        let degrees = cast.degrees(self.clock.now().total_hours);
        let metal = cast.melt.and_then(|it| content.metals.get(it.metal));
        let hard = metal.map_or(0., |metal| f64::from(metal.forges()));
        let minutes = Hot::minutes_until(degrees, hard);
        let firmness =
            metal.map_or(Firmness::Hard, |metal| metal.firmness(degrees));
        Some(
            MouldNews::builder()
                .block(block)
                .uses(cast.uses)
                .most(casting.uses)
                .melt(cast.melt)
                .degrees(Hot::shown(degrees))
                .firmness(firmness)
                .tenths((minutes / 6.).ceil() as u16)
                .build(),
        )
    }

    /// Look into a barrel, and foretell when it is done.
    #[expect(clippy::cast_sign_loss, reason = "no time left is negative")]
    fn barrel(&self, pos: BlockPos, block: BlockId) -> Insight {
        let barrel = self.barrels.at(pos);
        let hours = self.clock.now().total_hours;
        let tenths = barrel.sealed.map(|_| {
            let left = barrel.hours_left(hours, &self.content.0);
            (left.unwrap_or_default() * 10.).ceil() as u32
        });
        let dip = self.glowing().filter(|_| self.has_water(&barrel));
        let news = BarrelNews::builder().block(block).barrel(barrel);
        Insight::Barrel(news.tenths(tenths).dip(dip).build())
    }

    /// Follow the way out of a hopper by the rule of the server. What is in the container there
    /// only the server knows.
    fn outlet(&self, hopper: BlockPos) -> Option<Insight> {
        let block = |at| Some(self.terrain.cell(at)?.occupant());
        let blocks = &self.content.0.blocks;
        match Conveyor::outlet(hopper, |at| blocks.def(block(at)?)) {
            Outlet::Into(goal) => Some(Insight::Outlet(block(goal))),
            Outlet::Nowhere => Some(Insight::Outlet(None)),
            Outlet::Unknown => None,
        }
    }

    /// Tell whether somebody can dip steel into a barrel.
    fn has_water(&self, barrel: &Barrel) -> bool {
        let liquids = &self.content.0.liquids;
        let water = |it: ItemId| liquids.holding(it).any(|it| it.waters);
        barrel.sealed.is_none()
            && barrel.liquid.is_some_and(|it| water(it.item))
    }

    /// Measure the steel in the main hand, as long as it is hot and water hardens it, and ask
    /// the rule of the server what water does to it.
    fn glowing(&self) -> Option<Dip> {
        let bags = &self.player.inventory;
        let held = bags.held(bags.main_hand())?;
        let hours = self.clock.now().total_hours;
        let water = self.content.0.quench(held, hours)?;
        let degrees = Hot::shown(held.degrees(hours));
        Some(Dip { degrees, water })
    }

    /// Find whatever there is to know about the target.
    fn about(&mut self, aim: &Aim) -> Option<Insight> {
        if let Aim::Station { pos, .. }
        | Aim::Container { pos, .. }
        | Aim::Fixture(pos)
        | Aim::Lever(pos)
        | Aim::Pulley(pos)
        | Aim::Shaft(pos) = *aim
            && let Some(news) = self.train.at(pos)
        {
            return Some(Insight::Shaft(news));
        }
        match *aim {
            Aim::Cutting { pos, block } => self.growth(pos, block),
            Aim::Station { pos, block } => {
                self.growth(pos, block).or_else(|| self.tub(pos, block))
            },
            Aim::Hive { pos, block } => self.meadow(pos, block),
            Aim::Container { pos, block } => {
                let def = self.content.0.blocks.def(block)?;
                if def.conveys() == Some(Conveyor::Hopper) {
                    return self.outlet(pos);
                }
                let container = def.container.as_ref()?;
                let factor = container.spoilage;
                self.larder.keeping(pos, factor).map(Insight::Keeping)
            },
            Aim::Kiln { pos, .. } => self.pits.at(pos).map(Insight::Fire),
            Aim::Pile { pos, block, .. } => {
                self.pile(pos, block).map(Insight::Kiln)
            },
            Aim::Pit {
                replica: Some(pit), ..
            } => {
                let def = self.content.0.fire.as_ref()?.bloomery?;
                let inside = pit.bloomery.filter(|it| it.blooms.is_some())?;
                let hours = self.clock.now().total_hours;
                let degrees = inside.degrees(&def, hours);
                Some(Insight::Blooms(Hot::shown(degrees.into())))
            },
            Aim::Retort {
                replica: Some(pit),
                lit,
                ..
            } => {
                let def = self.content.0.fire.as_ref()?.retort?;
                let hours = self.clock.now().total_hours;
                let degrees = pit.retort?.degrees(&def, lit, hours);
                Some(Insight::Blooms(Hot::shown(degrees.into())))
            },
            Aim::Barrel { pos, block } => Some(self.barrel(pos, block)),
            Aim::Mould { pos, block } => {
                self.mould(pos, block).map(Insight::Mould)
            },
            Aim::Field { soil, .. } => {
                self.farms.get(soil).copied().map(Insight::Farm)
            },
            Aim::Anvil {
                stack: Some(stack), ..
            } => self.heat(&stack),
            // The ground below shallow water, for example, tells nothing about itself.
            _ => self.glowing().map(Insight::Dip),
        }
    }

    /// Measure hot metal, and foretell when it gets too hard.
    #[expect(clippy::cast_sign_loss, reason = "nothing is below zero")]
    fn heat(&self, stack: &ItemStack) -> Option<Insight> {
        let content = &self.content.0;
        let metal = content.workpiece(stack)?.metal;
        let hours = self.clock.now().total_hours;
        let degrees = stack.degrees(hours);
        let minutes = Hot::minutes_until(degrees, metal.forges().into());
        let left = minutes / 60.;
        let pace = self.climate.fields.calendar().game_hours_per_real_second();
        Some(Insight::Heat {
            degrees: Hot::shown(degrees),
            seconds: (left / pace).ceil() as u16,
        })
    }
}

impl Insight {
    /// Keep up with the crosshair, and report only what makes a difference.
    pub(in crate::hud) fn update(
        aim: Res<'_, Aim>,
        mut insight: ResMut<'_, Self>,
        mut around: Surroundings<'_, '_>,
    ) {
        insight.set_if_neq(around.about(&aim).unwrap_or_default());
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use voxelith_core::ColumnPos;

    use voxelith_core::{CellState, ChunkPos, HOURS_PER_DAY};
    use voxelith_protocol::{BlockBatch, PlantTended, TerrainEvent};

    use super::*;
    use crate::tests::Harness;

    /// Bins and pans are no plants, but their labels count the days all the same.
    #[test]
    fn stations_count_their_days() {
        let mut session = Harness::bundled(None);
        session.block(ChunkPos(IVec3::ZERO), BlockId::AIR);
        let content =
            Arc::clone(&session.0.world().resource::<ClientContent>().0);
        let pos = BlockPos(IVec3::new(7, 7, 9));
        for (block, about) in content.blocks.iter() {
            let Some(growth) = about.becomes else {
                continue;
            };
            session.0.insert_resource(Aim::Station { pos, block });
            let world = session.0.world_mut();
            world.write_message(Harness::edit(pos, CellState::from(block)));
            let news = PlantTended { pos, hour: 0 };
            world.write_message(TerrainEvent::Tended(news));
            session.0.update();
            let world = session.0.world();
            let now = world.resource::<ClientClock>().now().total_hours;
            let days = voxelith_core::days_left(growth.due(pos, 0) - now);
            let insight = *world.resource::<Insight>();
            assert_eq!(insight, Insight::Days(days), "{}", about.code);
        }
    }

    /// The label of a hopper follows its chutes to the container at the end.
    #[test]
    fn hoppers_tell_where_they_lead() {
        let mut session = Harness::bundled(None);
        session.block(ChunkPos(IVec3::ZERO), BlockId::AIR);
        let content =
            Arc::clone(&session.0.world().resource::<ClientContent>().0);
        let id = |code: &str| content.blocks.id(&format!("base:{code}"));
        let block = id("hopper").unwrap();
        let pos = BlockPos(IVec3::new(7, 7, 9));
        session.0.insert_resource(Aim::Container { pos, block });
        for (way, code, goal) in [
            (IVec3::ZERO, "hopper", None),
            (IVec3::NEG_Y, "chute-east", None),
            (IVec3::new(1, -1, 0), "millstone", id("millstone")),
            (IVec3::NEG_Y, "chest", id("chest")),
            (IVec3::NEG_Y, "barrel", None),
        ] {
            let cell = CellState::from(id(code).unwrap());
            let at = BlockPos(pos.0 + way);
            session.0.world_mut().write_message(Harness::edit(at, cell));
            session.0.update();
            let insight = *session.0.world().resource::<Insight>();
            assert_eq!(insight, Insight::Outlet(goal), "{code}");
        }
        // The land around has not come yet.
        let pos = BlockPos(IVec3::new(7, 0, 9));
        session.0.insert_resource(Aim::Container { pos, block });
        session.0.update();
        assert_eq!(*session.0.world().resource::<Insight>(), Insight::None);
    }

    /// A press only offers to make juice above a barrel with room for it.
    #[test]
    fn presses_look_for_a_barrel() {
        let mut session = Harness::bundled(None);
        session.block(ChunkPos(IVec3::ZERO), BlockId::AIR);
        let content =
            Arc::clone(&session.0.world().resource::<ClientContent>().0);
        let id = |code: &str| content.blocks.id(&format!("base:{code}"));
        let block = id("oil-press").unwrap();
        let pos = BlockPos(IVec3::new(7, 7, 9));
        session.0.insert_resource(Aim::Station { pos, block });
        let berries = session.stack("base:blueberry", 2).unwrap();
        let process = content
            .processing
            .find(block, Some(&berries), &content.items)
            .unwrap();
        for (code, catches) in [("chest", false), ("barrel", true)] {
            let cell = CellState::from(id(code).unwrap());
            let at = BlockPos(pos.0 - IVec3::Y);
            session.0.world_mut().write_message(Harness::edit(at, cell));
            session.0.update();
            let insight = *session.0.world().resource::<Insight>();
            let Insight::Tub(tub) = insight else {
                panic!("{insight:?}");
            };
            assert_eq!(tub.is_some(), catches, "{code}");
            let caught = process.is_caught(tub, Some(&berries), &content);
            assert_eq!(caught, catches, "{code}");
        }
    }

    /// The label foretells a cutting from the replicated hour and the local climate.
    #[test]
    fn cuttings_foretell_their_end() {
        let mut session = Harness::bundled(None);
        session.block(ChunkPos(IVec3::ZERO), BlockId::AIR);
        let content =
            Arc::clone(&session.0.world().resource::<ClientContent>().0);
        let block = content.blocks.id("base:strawberry-cutting").unwrap();
        let growth = content.blocks.def(block).unwrap().regrows().unwrap();
        let pos = BlockPos(IVec3::new(7, 7, 9));
        session.0.insert_resource(Aim::Cutting { pos, block });
        // The map counts in half degrees and in shares of 255.
        for (half_degrees, rain, climate) in [
            (20, 200, Climate::Suitable),
            (-20, 200, Climate::TooCold),
            (60, 200, Climate::TooHot),
            (20, 40, Climate::TooDry),
        ] {
            let grid = Harness::climate_of(
                ColumnPos::default(),
                half_degrees,
                rain,
                0,
            );
            let world = session.0.world_mut();
            world.write_message(TerrainEvent::Climate(grid));
            world.write_message(Harness::edit(pos, CellState::from(block)));
            session.0.update();
            let world = session.0.world();
            if world.resource::<Tended>().get(pos).is_none() {
                // Without its hour nobody can tell the day.
                assert_eq!(*world.resource::<Insight>(), Insight::None);
            }
            for hour in [12, 0] {
                let news = PlantTended { pos, hour };
                let world = session.0.world_mut();
                world.write_message(TerrainEvent::Tended(news));
                session.0.update();
                let world = session.0.world();
                let now = world.resource::<ClientClock>().now().total_hours;
                let left = (growth.due(pos, hour) - now) / HOURS_PER_DAY;
                assert!((9. ..=14.).contains(&left), "{left}");
                #[expect(clippy::cast_sign_loss, reason = "checked above")]
                let days = left.ceil() as u32;
                let expected = Insight::Cutting { climate, days };
                assert_eq!(*world.resource::<Insight>(), expected);
            }
        }
        // Snow around the cutting changes nothing, but its bush counts no days.
        let snow = content.blocks.id("base:snow-layer-1").unwrap();
        let bush = content.blocks.id("base:berry-bush-strawberry").unwrap();
        let snowed = CellState {
            block: snow,
            inner: Some(content.blocks.id("base:grass-short").unwrap()),
        };
        let other = BlockPos(pos.0 + IVec3::X);
        for (at, cell, kept) in [
            (other, snowed, true),
            (pos, CellState::from(block), true),
            (pos, CellState::from(bush), false),
        ] {
            session.0.world_mut().write_message(Harness::edit(at, cell));
            session.0.update();
            let tended = session.0.world().resource::<Tended>();
            assert_eq!(tended.get(pos).is_some(), kept, "{cell:?}");
            // A layer without any cutting takes up no room.
            assert_eq!(tended.iter().next().is_none(), !kept, "{cell:?}");
        }
    }

    /// Nobody looks for leaks around cold firewood, and around a burning kiln only twice per
    /// second. The state of the pile itself is always the latest.
    #[test]
    fn kilns_are_looked_around_now_and_then() {
        let mut session = Harness::bundled(None);
        session.block(ChunkPos(IVec3::ZERO), BlockId::AIR);
        let millis = Duration::from_millis(100);
        session.0.insert_resource(
            bevy::time::TimeUpdateStrategy::ManualDuration(millis),
        );
        let content =
            Arc::clone(&session.0.world().resource::<ClientContent>().0);
        let id = |code: &str| content.blocks.id(code).unwrap();
        let pos = BlockPos(IVec3::new(7, 7, 9));
        let pit = FirePit::builder().pos(pos).fuel_minutes(0);
        let pile = Smoulder::builder().logs(32).build();
        let fire = session.0.world_mut().spawn(pit.pile(Some(pile)).build());
        let fire = fire.id();
        let earth = id("base:rammed-earth");
        let look = |session: &mut Harness, block, around, charred| {
            let world = session.0.world_mut();
            let mut pit = world.get_mut::<FirePit>(fire).unwrap();
            pit.pile = Some(Smoulder { charred, ..pile });
            world.write_message(Harness::edit(pos, block));
            for face in voxelith_core::Face::ALL {
                let side = BlockPos(pos.0 + face.normal());
                world.write_message(Harness::edit(side, around));
            }
            let buried = false;
            world.insert_resource(Aim::Pile { pos, block, buried });
            session.0.update();
            match *session.0.world().resource::<Insight>() {
                Insight::Kiln(news) => {
                    let charred = news.pile.map(|pile| pile.charred);
                    (news.flaw.is_some(), charred)
                },
                ref other => panic!("{other:?}"),
            }
        };
        let cold = id("base:firewood-pile-4");
        let session = &mut session;
        assert_eq!(look(session, cold, BlockId::AIR, 0), (false, None));
        let lit = id("base:firewood-pile-lit");
        assert_eq!(look(session, lit, BlockId::AIR, 1), (true, Some(1)));
        for charred in 2..6 {
            let seen = look(session, lit, earth, charred);
            assert_eq!(seen, (true, Some(charred)));
        }
        assert_eq!(look(session, lit, earth, 9), (false, Some(9)));
    }

    /// The land around a hive is looked over at once, and then only twice per second. Nobody
    /// looks around a wild nest.
    #[test]
    fn hives_are_looked_around_now_and_then() {
        let mut session = Harness::bundled(None);
        for (x, y, z) in (-1..=1)
            .flat_map(|x| (-1..=1).map(move |z| (x, z)))
            .flat_map(|(x, z)| (0..=1).map(move |y| (x, y, z)))
        {
            session.block(ChunkPos(IVec3::new(x, y, z)), BlockId::AIR);
        }
        let millis = Duration::from_millis(100);
        session.0.insert_resource(
            bevy::time::TimeUpdateStrategy::ManualDuration(millis),
        );
        let content =
            Arc::clone(&session.0.world().resource::<ClientContent>().0);
        let id = |code: &str| content.blocks.id(code).unwrap();
        let (skep, wild) = (id("base:skep"), id("base:wild-beehive"));
        let poppy = CellState::from(id("base:flower-poppy"));
        let pos = BlockPos(IVec3::new(8, 16, 8));
        let look = |session: &mut Harness, block, flowers: &[i32]| {
            let changes = flowers
                .iter()
                .map(|&x| (BlockPos(IVec3::new(x, 16, 9)).local(), poppy));
            let batch = BlockBatch {
                chunk: pos.chunk(),
                changes: changes.collect(),
            };
            let world = session.0.world_mut();
            world.write_message(TerrainEvent::Batch(batch));
            world.insert_resource(Aim::Hive { pos, block });
            session.0.update();
            match *session.0.world().resource::<Insight>() {
                Insight::Meadow(meadow) => Some(meadow.flowers),
                _ => None,
            }
        };
        assert_eq!(look(&mut session, skep, &[4]), Some(1));
        for _ in 0..4 {
            assert_eq!(look(&mut session, skep, &[5]), Some(1));
        }
        assert_eq!(look(&mut session, skep, &[]), Some(2));
        assert_eq!(look(&mut session, wild, &[]), None);
    }
}
