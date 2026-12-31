//! Mirror the fire pits of the loaded world and show their food and pots.
mod effects;
mod flames;
mod pot;

use std::{collections::HashMap, time::Duration};

use bevy::{
    ecs::system::SystemParam, math::DVec3, prelude::*,
    time::common_conditions::on_timer,
};
use typed_builder::TypedBuilder;
use voxelith_core::BlockId;
use voxelith_core::{
    BlockPos, BlockShape, Content, ContentError, FireContent, ItemId, PitTop,
    Pot, ShapeBox,
};
use voxelith_protocol::{FirePit, ItemPosition, Noise};

pub(crate) use effects::ParticleSheet;
pub(crate) use flames::FlamePlugin;
pub(crate) use pot::PotNews;

use crate::{
    ClientContent, ClientSet, ClientState, Motion, Paused,
    chunks::TerrainQuery,
    items::{ItemLook, ItemRenderer, RestingItem, RestingPlace},
    session::SessionResources,
    shafts::Rumble,
};

pub(crate) struct FirePlugin;

impl FirePlugin {
    /// A little shorter than the recording of a furnace, so that it never stops.
    const ROAR: Duration = Duration::from_millis(2850);
}

impl Plugin for FirePlugin {
    /// Lay the food down before the item renderer looks for new items in the same frame.
    fn build(&self, app: &mut App) {
        // Session entry installs the index before the first replicated pit.
        app.session_cleanup::<ClientFire>()
            .session_resource::<PitIndex>()
            // Replica positions are fixed for the lifetime of a server pit entity.
            .add_observer(PitIndex::add)
            .add_observer(PitIndex::remove)
            .add_systems(
                Update,
                (
                    RackDisplay::sync
                        .after(ClientSet::Present)
                        .before(ItemRenderer::attach),
                    Pits::roar
                        .run_if(not(Paused::is_paused))
                        .run_if(on_timer(Self::ROAR)),
                    Pits::hum
                        .run_if(not(Paused::is_paused))
                        .run_if(on_timer(Rumble::PAUSE)),
                )
                    .run_if(in_state(ClientState::Playing)),
            );
    }
}

/// The negotiated fire blocks, and where things stand on a pit.
#[derive(Resource, TypedBuilder)]
pub(crate) struct ClientFire {
    pub content: FireContent,
    /// The place of the food above the corner.
    rack: DVec3,
    /// The middle of the cell of a pot, which stands on the logs.
    pot: DVec3,
    /// The food in an oven and the room for it between the walls, if there are ovens.
    #[builder(default)]
    chamber: Option<(DVec3, f32)>,
    /// The metal in a forge and the room for it, if there are forges.
    #[builder(default)]
    coals: Option<(DVec3, f32)>,
}

impl ClientFire {
    /// How far a meal lies above its place in a bowl, so that its rim ends below the lip
    /// of the pot and only the food shows.
    const FILLING: f64 = 4. / 16.;

    /// How far whatever has boiled down lies above the middle of its pot, in full view.
    const DREGS: f64 = 1. / 16.;

    /// Measure the hollow of an oven: food lies in the middle of its floor, in sight from both
    /// ends, and between two walls.
    fn chamber(shape: &BlockShape) -> (DVec3, f32) {
        /// The middle of the cell in sixteenths of a block.
        const MIDDLE: u8 = 8;
        let covers = |[low, high]: [u8; 2], at: u8| (low..high).contains(&at);
        // How far a box reaches along each axis.
        let spans = |part: &ShapeBox| {
            let ([west, bottom, north], [east, top, south]) =
                (part.min, part.max);
            [[west, east], [bottom, top], [north, south]]
        };
        let floor = shape
            .collision_boxes()
            .filter(|part| {
                let [x, _, z] = spans(part);
                covers(x, MIDDLE) && covers(z, MIDDLE)
            })
            .map(|part| part.max[1])
            .max()
            .unwrap_or_default();
        let walls = shape.collision_boxes().filter(|part| {
            let [_, y, z] = spans(part);
            covers(y, floor) && covers(z, MIDDLE)
        });
        let [west, east] = walls.fold([0, 16], |[west, east], part| {
            let [[low, high], ..] = spans(part);
            if high <= MIDDLE {
                [west.max(high), east]
            } else {
                [west, east.min(low)]
            }
        });
        let middle = DVec3::new(
            f64::from(west + east) / 32.,
            f64::from(floor) / 16. + ItemPosition::HALF,
            0.5,
        );
        (middle, f32::from(east - west) / 16.)
    }

    /// Tell how far the block of a pot is moved from the corner of its pit.
    fn standing(&self) -> DVec3 {
        self.pot - 0.5
    }

    /// Lay out what stands on a pit, which is the food alone or a pot with a meal in it.
    fn shown(
        &self,
        pit: &FirePit,
        content: &Content,
    ) -> [Option<(RestingItem, ItemPosition)>; 2] {
        let corner = pit.pos.0.as_dvec3();
        let place = |item: ItemId, place, at| {
            let look = item.into();
            (RestingItem { look, place }, ItemPosition(corner + at))
        };
        if let Some(forge) = pit.forge
            && let Some(work) = forge.work
            && let Some((spot, width)) = self.coals
        {
            let room = RestingPlace::Between(width);
            let look = ItemLook::of(&work, forge.degrees.into(), content);
            let item = RestingItem { look, place: room };
            return [Some((item, ItemPosition(corner + spot))), None];
        }
        match pit.top {
            Some(PitTop::Rack(rack)) => {
                // Only an oven has a heat of its own.
                let chamber = self.chamber.filter(|_| pit.heat.is_some());
                let (room, spot) = chamber.map_or(
                    (RestingPlace::Open, self.rack),
                    |(spot, width)| (RestingPlace::Between(width), spot),
                );
                [Some(place(rack.stack.item, room, spot)), None]
            },
            Some(PitTop::Pot(pot)) => {
                let meal = match pot {
                    Pot::Meal(meal) => Some(place(
                        meal.item,
                        RestingPlace::Cell,
                        self.pot + DVec3::Y * Self::FILLING,
                    )),
                    Pot::Dry(left) => Some(place(
                        left.item,
                        RestingPlace::Open,
                        self.pot + DVec3::Y * Self::DREGS,
                    )),
                    Pot::Raw { .. } | Pot::Brine { .. } | Pot::Empty => None,
                };
                let vessel = self.content.pot.map(|own| {
                    place(own.vessel(&pot), RestingPlace::Cell, self.pot)
                });
                [vessel, meal]
            },
            None => [None, None],
        }
    }
}

impl TryFrom<&Content> for ClientFire {
    type Error = ContentError;

    /// Resolve the blocks and the rack once per handshake, in the server's block order.
    fn try_from(content: &Content) -> Result<Self, Self::Error> {
        let fire = FireContent::try_from(content)?;
        let pit = content.blocks.def(fire.pit.cold).expect("resolved pit");
        let logs = pit.shape.collision_boxes();
        let surface = logs
            .map(|part| part.to_aabb(BlockPos(IVec3::ZERO)))
            .max_by(|a, b| a.max.y.total_cmp(&b.max.y))
            .map_or(DVec3::new(0.5, 0., 0.5), |log| {
                // Rest a quarter of the way along the top log, beside the flames.
                log.min + (log.max - log.min) * DVec3::new(0.25, 1., 0.5)
            });
        let oven = fire.oven.and_then(|oven| content.blocks.def(oven.lit));
        let forge = fire.forge.and_then(|it| content.blocks.def(it.lit));
        Ok(Self::builder()
            .chamber(oven.map(|oven| Self::chamber(&oven.shape)))
            .coals(forge.map(|forge| Self::chamber(&forge.shape)))
            .content(fire)
            .rack(surface + DVec3::Y * ItemPosition::HALF)
            .pot(DVec3::new(0.5, surface.y + 0.5, 0.5))
            .build())
    }
}

/// Index pit replicas independently of rack occupancy and terrain arrival order.
#[derive(Resource, Default)]
pub(crate) struct PitIndex(HashMap<BlockPos, Entity>);

impl PitIndex {
    /// Make a newly replicated pit available to the current frame's ray query.
    fn add(
        event: On<'_, '_, Add<FirePit>>,
        pits: Query<'_, '_, &FirePit>,
        mut index: ResMut<'_, Self>,
    ) {
        let pit = pits.get(event.entity).expect("added pit");
        index.0.insert(pit.pos, event.entity);
    }

    /// Forget unloaded pits without evicting a newer replica at the same position.
    fn remove(
        event: On<'_, '_, Remove<FirePit>>,
        pits: Query<'_, '_, &FirePit>,
        mut index: ResMut<'_, Self>,
    ) {
        let pit = pits.get(event.entity).expect("removed pit");
        if index.0.get(&pit.pos) == Some(&event.entity) {
            index.0.remove(&pit.pos);
        }
    }
}

/// Look up the replica of a pit, an oven or a kiln by its block.
#[derive(SystemParam)]
pub(crate) struct Pits<'w, 's> {
    index: Res<'w, PitIndex>,
    pits: Query<'w, 's, &'static FirePit>,
}

impl Pits<'_, '_> {
    /// Read what the server says about the fire here. Terrain and entity replication can
    /// arrive in different frames.
    pub(crate) fn at(&self, pos: BlockPos) -> Option<FirePit> {
        self.pits.get(*self.index.0.get(&pos)?).ok().copied()
    }

    /// Find the nearest of these burning blocks that an ear can hear.
    fn nearest(
        &self,
        lit: &[Option<BlockId>],
        (terrain, motion): (&TerrainQuery<'_>, &Motion),
    ) -> Option<DVec3> {
        let ear = motion.pose.eye();
        let burning = self.pits.iter().filter(|pit| {
            let burns = terrain.target(pit.pos);
            burns.is_some() && lit.contains(&burns)
        });
        let middles = burning.map(|pit| pit.pos.0.as_dvec3() + 0.5);
        let nearest = middles.min_by(|a, b| {
            a.distance_squared(ear).total_cmp(&b.distance_squared(ear))
        });
        nearest.filter(|at| at.distance(ear) < Noise::REACH)
    }

    /// Let the nearest burning furnace be heard.
    fn roar(
        pits: Pits<'_, '_>,
        (fire, terrain): (Res<'_, ClientFire>, TerrainQuery<'_>),
        motion: Res<'_, Motion>,
        mut rumbles: MessageWriter<'_, Rumble>,
    ) {
        let lit = [
            fire.content.bloomery.map(|def| def.lit),
            fire.content.retort.map(|def| def.lit),
        ];
        let at = pits.nearest(&lit, (&terrain, &motion));
        let sound = Rumble::ROAR;
        rumbles.write_batch(at.map(|at| Rumble { sound, at }));
    }

    /// Let the nearest burning kiln be heard, whose recording has another length.
    fn hum(
        pits: Pits<'_, '_>,
        (fire, terrain): (Res<'_, ClientFire>, TerrainQuery<'_>),
        motion: Res<'_, Motion>,
        mut rumbles: MessageWriter<'_, Rumble>,
    ) {
        let lit = [fire.content.dome.map(|def| def.lit)];
        let at = pits.nearest(&lit, (&terrain, &motion));
        let sound = Rumble::KILN;
        rumbles.write_batch(at.map(|at| Rumble { sound, at }));
    }
}

/// Link the display lifetime to the replica without inheriting a transform.
#[derive(Component)]
#[relationship(relationship_target = RackDisplay)]
struct OnRack(Entity);

/// Everything that a pit shows on top of it.
#[derive(Component)]
#[relationship_target(relationship = OnRack, linked_spawn)]
struct RackDisplay(Vec<Entity>);

impl RackDisplay {
    /// Update occupied pits and let linked despawn handle replica unloads.
    fn sync(
        mut commands: Commands<'_, '_>,
        pits: Query<
            '_,
            '_,
            (Entity, &FirePit, Option<&Self>),
            Changed<FirePit>,
        >,
        mut items: Query<'_, '_, (&mut RestingItem, &mut ItemPosition)>,
        (fire, content): (Res<'_, ClientFire>, Res<'_, ClientContent>),
    ) {
        for (owner, pit, display) in &pits {
            let mut old = display.into_iter().flat_map(|old| &old.0).copied();
            for (item, position) in
                fire.shown(pit, &content.0).into_iter().flatten()
            {
                if let Some(old) = old.next() {
                    let (mut old, mut anchor) =
                        items.get_mut(old).expect("linked rack display");
                    // Progress and fuel changes alone do not invalidate the mesh.
                    old.set_if_neq(item);
                    anchor.set_if_neq(position);
                } else {
                    commands.spawn((item, position, OnRack(owner)));
                }
            }
            for gone in old {
                commands.entity(gone).despawn();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use voxelith_core::ColumnPos;

    use super::*;
    use crate::{ClientContent, tests::Harness};
    use bevy::time::TimeUpdateStrategy;
    use std::time::Duration;
    use voxelith_core::{ChunkPos, ItemStack, Rack};
    use voxelith_protocol::ForgeWork;

    /// A late removal must not hide the replacement replica at the same block.
    #[test]
    fn pit_index_keeps_replacement() {
        let mut session = Harness::bundled(None);
        let world = session.0.world_mut();
        let pit = FirePit::builder()
            .pos(BlockPos(IVec3::ZERO))
            .fuel_minutes(1)
            .build();
        let old = world.spawn(pit).id();
        let new = world.spawn(pit).id();
        world.despawn(old);
        assert_eq!(world.resource::<PitIndex>().0.get(&pit.pos), Some(&new));
        world.despawn(new);
        assert!(world.resource::<PitIndex>().0.is_empty());
    }

    /// Check spawn, stable transforms, cooking, emptying and pit despawn.
    #[test]
    fn food_follows_the_rack() {
        let mut session = Harness::bundled(None);
        let world = session.0.world_mut();
        let content = &world.resource::<ClientContent>().0;
        let lit = content.blocks.id("base:fire-pit-lit").unwrap();
        let [raw, cooked] =
            ["base:bolete", "base:roasted-bolete"].map(|code| {
                let item = content.items.id(code).unwrap();
                ItemStack::fresh(item, 3, content).unwrap()
            });
        let pit = FirePit::builder()
            .pos(BlockPos(IVec3::new(3, 4, 5)))
            .fuel_minutes(120)
            .build();
        let pit = world.spawn(pit).id();
        let mut items = world.query::<(Entity, &RestingItem, &Transform)>();
        session.block(ChunkPos(IVec3::ZERO), lit);
        session.light(ColumnPos::default());
        let mut show = |session: &mut Harness, rack: Option<ItemStack>| {
            let world = session.0.world_mut();
            world.get_mut::<FirePit>(pit).unwrap().top = rack.map(|stack| {
                PitTop::Rack(Rack {
                    stack,
                    cooked_hours: 0.,
                })
            });
            session.0.update();
            let world = session.0.world();
            items.iter(world).next().map(|(entity, item, place)| {
                // A mushroom keeps its three dimensions before and after cooking.
                let layers = world.get::<Children>(entity).unwrap();
                session.assert_model_faces(layers[0]);
                (entity, item.look.item, *place)
            })
        };
        assert_eq!(show(&mut session, None), None);
        let (entity, item, place) = show(&mut session, Some(raw)).unwrap();
        assert_eq!(item, raw.item);
        // Its mesh begins at the bottom, right on the top log.
        assert_eq!(place.translation, Vec3::new(3.25, 4.4375, 5.75));
        assert_eq!(place.scale, Vec3::splat(0.3));
        // Food on a rack neither spins nor bobs while time goes on.
        session
            .0
            .insert_resource(TimeUpdateStrategy::ManualDuration(
                Duration::from_millis(125),
            ));
        assert_eq!(
            show(&mut session, Some(cooked)),
            Some((entity, cooked.item, place))
        );
        assert_eq!(show(&mut session, None), None);
        // In an oven it lies on the floor, clear of the walls.
        let world = session.0.world_mut();
        world.get_mut::<FirePit>(pit).unwrap().heat = Some(0);
        let (entity, _, place) = show(&mut session, Some(raw)).unwrap();
        assert_eq!(place.translation, Vec3::new(3.5, 4.1875, 5.5));
        session.0.world_mut().despawn(pit);
        // The relationship and index must clean up even without another playing frame.
        let world = session.0.world();
        assert!(world.get_entity(entity).is_err());
        assert!(world.resource::<PitIndex>().0.is_empty());
    }

    /// A pot stands on the logs at its full size, and a meal shows up inside of it.
    #[test]
    fn a_pot_stands_on_the_pit() {
        let mut session = Harness::bundled(None);
        let world = session.0.world_mut();
        let content = Arc::clone(&world.resource::<ClientContent>().0);
        let item = |code: &str| content.items.id(code).unwrap();
        let lit = content.blocks.id("base:fire-pit-lit").unwrap();
        let meal = ItemStack::builder()
            .item(item("base:meal-stew"))
            .count(2)
            .build();
        let pit = FirePit::builder()
            .pos(BlockPos(IVec3::new(3, 4, 5)))
            .fuel_minutes(120)
            .build();
        let pit = world.spawn(pit).id();
        let mut items = world.query::<(&RestingItem, &Transform)>();
        session.block(ChunkPos(IVec3::ZERO), lit);
        session.light(ColumnPos::default());
        let stand = Vec3::new(3.5, 4.9375, 5.5);
        let raise = Vec3::Y * 0.25;
        let pot = item("base:cooking-pot");
        // The cell of each model is as large as a block.
        let cell = |session: &Harness, item, place: &Transform| {
            [Vec3::splat(0.5), Vec3::ONE].map(|point| {
                place.transform_point(session.mesh_point(item, point))
            })
        };
        for (shown, expected) in [
            (Pot::WATER, vec![(item("base:cooking-pot-water"), stand)]),
            (
                Pot::Meal(meal),
                vec![(pot, stand), (meal.item, stand + raise)],
            ),
            (Pot::Empty, vec![(pot, stand)]),
        ] {
            let world = session.0.world_mut();
            world.get_mut::<FirePit>(pit).unwrap().top =
                Some(PitTop::Pot(shown));
            session.0.update();
            let world = session.0.world();
            let found: Vec<_> = items
                .iter(world)
                .map(|(item, place)| {
                    let [middle, corner] =
                        cell(&session, item.look.item, place);
                    let half = corner - middle;
                    assert!(half.abs_diff_eq(Vec3::splat(0.5), 1e-5));
                    (item.look.item, (middle * 64.).round() / 64.)
                })
                .collect();
            assert_eq!(found, expected, "{shown:?}");
        }
        session.0.world_mut().despawn(pit);
        assert_eq!(items.iter(session.0.world()).count(), 0);
    }

    /// Metal in the coals is as hot as the forge, which a client learns from the pit alone.
    #[test]
    fn metal_glows_in_a_forge() {
        let mut session = Harness::bundled(None);
        let world = session.0.world_mut();
        let content = Arc::clone(&world.resource::<ClientContent>().0);
        let lit = content.blocks.id("base:forge-lit").unwrap();
        let ingot = content.items.id("base:copper-ingot").unwrap();
        let stack = ItemStack::builder().item(ingot).count(1).build();
        let pit = FirePit::builder()
            .pos(BlockPos(IVec3::new(3, 4, 5)))
            .fuel_minutes(120)
            .build();
        let pit = world.spawn(pit).id();
        session.block(ChunkPos(IVec3::ZERO), lit);
        for degrees in [20, 1000] {
            let world = session.0.world_mut();
            world.get_mut::<FirePit>(pit).unwrap().forge = Some(
                ForgeWork::builder()
                    .work(Some(stack))
                    .degrees(degrees)
                    .build(),
            );
            session.0.update();
            let world = session.0.world_mut();
            let mut items = world.query::<&RestingItem>();
            let look = items.single(world).unwrap().look;
            let hot = ItemLook::of(&stack, degrees.into(), &content);
            assert_eq!(look, hot);
            assert_eq!(look == ingot.into(), degrees == 20);
        }
    }
}
