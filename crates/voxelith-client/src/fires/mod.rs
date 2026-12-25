//! Mirror the fire pits of the loaded world and lay their food on the rack.
mod effects;
mod flames;

use std::collections::HashMap;

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{BlockPos, Content, ContentError, FireContent};
use voxelith_protocol::{FirePit, ItemPosition};

pub(crate) use effects::ParticleSheet;
pub(crate) use flames::FlamePlugin;

use crate::{
    ClientSet, ClientState,
    items::{ItemRenderer, RestingItem},
    session::SessionResources,
};

pub(crate) struct FirePlugin;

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
                RackDisplay::sync
                    .after(ClientSet::Present)
                    .before(ItemRenderer::attach)
                    .run_if(in_state(ClientState::Playing)),
            );
    }
}

/// The negotiated fire blocks, and the place of the food above the corner of a pit.
#[derive(Resource)]
pub(crate) struct ClientFire {
    pub content: FireContent,
    rack: DVec3,
}

impl TryFrom<&Content> for ClientFire {
    type Error = ContentError;

    /// Resolve the blocks and the rack once per handshake, in the server's block order.
    fn try_from(content: &Content) -> Result<Self, Self::Error> {
        let fire = FireContent::try_from(content)?;
        let pit = content.blocks.def(fire.pit).expect("resolved pit");
        let logs = pit.shape.collision_boxes();
        let surface = logs
            .map(|part| part.to_aabb(BlockPos(IVec3::ZERO)))
            .max_by(|a, b| a.max.y.total_cmp(&b.max.y))
            .map_or(DVec3::new(0.5, 0., 0.5), |log| {
                // Rest a quarter of the way along the top log, beside the flames.
                log.min + (log.max - log.min) * DVec3::new(0.25, 1., 0.5)
            });
        Ok(Self {
            content: fire,
            rack: surface + DVec3::Y * ItemPosition::HALF,
        })
    }
}

/// Index pit replicas independently of rack occupancy and terrain arrival order.
#[derive(Resource, Default)]
pub(crate) struct PitIndex(pub HashMap<BlockPos, Entity>);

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

/// Link the display lifetime to the replica without inheriting a transform.
#[derive(Component)]
#[relationship(relationship_target = RackDisplay)]
struct OnRack(Entity);

/// Each pit may own at most one displayed stack.
#[derive(Component)]
#[relationship_target(relationship = OnRack, linked_spawn)]
struct RackDisplay(Entity);

impl RackDisplay {
    /// Update occupied racks and let linked despawn handle replica unloads.
    fn sync(
        mut commands: Commands<'_, '_>,
        pits: Query<
            '_,
            '_,
            (Entity, &FirePit, Option<&Self>),
            Changed<FirePit>,
        >,
        mut items: Query<'_, '_, (&mut RestingItem, &mut ItemPosition)>,
        fire: Res<'_, ClientFire>,
    ) {
        for (owner, pit, display) in &pits {
            let Some((stack, _)) = pit.rack else {
                if let Some(display) = display {
                    commands.entity(display.0).despawn();
                }
                continue;
            };
            let position = ItemPosition(pit.pos.0.as_dvec3() + fire.rack);
            let item = RestingItem(stack.item);
            if let Some(display) = display {
                let (mut old, mut anchor) =
                    items.get_mut(display.0).expect("linked rack display");
                // Progress and fuel changes alone do not invalidate the mesh.
                old.set_if_neq(item);
                anchor.set_if_neq(position);
            } else {
                commands.spawn((item, position, OnRack(owner)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientContent, tests::Harness};
    use bevy::time::TimeUpdateStrategy;
    use std::time::Duration;
    use voxelith_core::{ChunkPos, ItemStack};

    /// A late removal must not hide the replacement replica at the same block.
    #[test]
    fn pit_index_keeps_replacement() {
        let mut session = Harness::bundled(None);
        let world = session.0.world_mut();
        let pit = FirePit {
            pos: BlockPos(IVec3::ZERO),
            fuel_minutes: 1,
            rack: None,
        };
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
        let pit = FirePit {
            pos: BlockPos(IVec3::new(3, 4, 5)),
            fuel_minutes: 120,
            rack: None,
        };
        let pit = world.spawn(pit).id();
        let mut items = world.query::<(Entity, &RestingItem, &Transform)>();
        session.block(ChunkPos(IVec3::ZERO), lit);
        session.light(IVec2::ZERO);
        let mut show = |session: &mut Harness, rack| {
            let world = session.0.world_mut();
            world.get_mut::<FirePit>(pit).unwrap().rack = rack;
            session.0.update();
            let world = session.0.world();
            items.iter(world).next().map(|(entity, item, place)| {
                // A mushroom keeps its three dimensions before and after cooking.
                let layers = world.get::<Children>(entity).unwrap();
                session.assert_model_faces(layers[0]);
                (entity, item.0, *place)
            })
        };
        assert_eq!(show(&mut session, None), None);
        let (entity, item, place) =
            show(&mut session, Some((raw, 30))).unwrap();
        assert_eq!(item, raw.item);
        assert_eq!(place.translation, Vec3::new(3.25, 4.5625, 5.75));
        // Food on a rack neither spins nor bobs while time goes on.
        session
            .0
            .insert_resource(TimeUpdateStrategy::ManualDuration(
                Duration::from_millis(125),
            ));
        assert_eq!(
            show(&mut session, Some((cooked, 100))),
            Some((entity, cooked.item, place))
        );
        assert_eq!(show(&mut session, None), None);
        let (entity, ..) = show(&mut session, Some((raw, 0))).unwrap();
        session.0.world_mut().despawn(pit);
        // The relationship and index must clean up even without another playing frame.
        let world = session.0.world();
        assert!(world.get_entity(entity).is_err());
        assert!(world.resource::<PitIndex>().0.is_empty());
    }
}
