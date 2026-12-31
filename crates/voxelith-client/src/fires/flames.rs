//! Let nearby fires give off flames, sparks and smoke.
use std::collections::{HashMap, HashSet};

use bevy::{
    asset::AssetEventSystems, ecs::system::SystemParam, math::DVec3, prelude::*,
};
use bevy_hanabi::{
    EffectAsset, EffectMaterial, EffectProperties, EffectSpawner,
    EffectSystems, ParticleEffect,
};
use typed_builder::TypedBuilder;
use voxelith_climate::Wind;
use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, CharStage, Charring, Face, PartKind,
    PitTop, Pot, Smoulder,
};
use voxelith_protocol::FirePit;

use super::{ClientFire, effects::ParticleSheet};
use crate::{
    AppState, ClientAssets, ClientContent, ClientLight, ClientSet, ClientState,
    WorldCamera, chunks::TerrainQuery, render::RenderOrigin,
    session::SessionResources, shafts::Shafts, sky::Lightmap, view::CameraView,
    wind::LocalWind,
};

/// Only a window shows particles, because they live on the GPU.
pub(crate) struct FlamePlugin;

impl Plugin for FlamePlugin {
    /// Follow the fires after terrain, camera and light have settled.
    fn build(&self, app: &mut App) {
        app.session_cleanup::<Flames>()
            // New shaders must reach the renderer together with the effect that needs them,
            // or the library reports an error for a frame.
            .configure_sets(
                PostUpdate,
                EffectSystems::CompileEffects.before(AssetEventSystems),
            )
            .add_systems(OnEnter(ClientState::Playing), Flames::prepare)
            .add_systems(
                Update,
                (Flames::sync, Flames::rub, Emitter::animate)
                    .chain()
                    .after(ClientSet::Present)
                    .run_if(in_state(ClientState::Playing)),
            );
    }
}

/// One kind of particle, ready to be shown over any number of fires.
struct Kind {
    effect: Handle<EffectAsset>,
    /// Smoke shows the light around it.
    lit: bool,
    /// The longest life of a particle in seconds.
    life: f32,
}

/// The particles of all blocks in the order of the server.
#[derive(Resource, TypedBuilder)]
struct Flames {
    kinds: HashMap<BlockId, Vec<Kind>>,
    /// The pot of water, whose particles rise while something cooks in it.
    #[builder(default)]
    pot: Option<BlockId>,
    /// The same with salt water in it.
    #[builder(default)]
    brine: Option<BlockId>,
    /// The pulley whose smoke rises from a belt that slips.
    #[builder(default)]
    pulley: Option<BlockId>,
}

impl Flames {
    /// How far away a fire shows particles, in blocks.
    const RANGE: f32 = 64.;
    /// Over how many blocks they fade in before that.
    const FADE: f32 = 16.;

    /// Translate the particles of every block once per session.
    fn prepare(
        mut commands: Commands<'_, '_>,
        content: Res<'_, ClientContent>,
        fire: Res<'_, ClientFire>,
        assets: Res<'_, ClientAssets>,
        mut effects: ResMut<'_, Assets<EffectAsset>>,
    ) {
        let blocks = content.0.blocks.iter();
        let kinds = blocks.filter(|(_, def)| !def.art.particles.is_empty());
        let kinds = kinds.map(|(id, def)| {
            let kinds = def.art.particles.iter().map(|kind| Kind {
                effect: effects.add(assets.particles.effect(kind)),
                lit: kind.lit,
                life: kind.life[1],
            });
            (id, kinds.collect())
        });
        let pot = fire.content.pot;
        let block = |item| content.0.items.def(item)?.block;
        let kinds: HashMap<BlockId, Vec<_>> = kinds.collect();
        let mut smokes = kinds.keys().copied();
        let pulley = smokes.find(|&id| {
            let part = content.0.power.part(id);
            part.is_some_and(|it| it.kind == PartKind::Pulley)
        });
        let flames = Self::builder()
            .kinds(kinds)
            .pulley(pulley)
            .pot(pot.and_then(|pot| block(pot.filled)))
            .brine(pot.and_then(|pot| block(pot.brine?.pot)));
        commands.insert_resource(flames.build());
    }

    /// Find what rises from a pile of firewood, and where.
    ///
    /// Flames come out where the air gets in. The smoke of a closed kiln finds its way through
    /// the roof, and gets thin once there is charcoal inside.
    fn kiln(
        block: BlockId,
        pos: BlockPos,
        pile: Smoulder,
        terrain: &TerrainQuery<'_>,
        blocks: &BlockRegistry,
    ) -> Alight {
        let open = |face: &Face| {
            let beside = terrain.cell(BlockPos(pos.0 + face.normal()));
            let def = beside.and_then(|cell| blocks.shut(cell.block));
            def.is_some_and(|def| !def.seals(face.opposite()))
        };
        let stage = pile.stage();
        // Most flames rise, so a hole above counts before one at the side.
        let mut sides = [Face::Up].into_iter().chain(Face::ALL);
        let leak = sides.find(open).filter(|_| stage == CharStage::Open);
        let plume = if let Some(leak) = leak {
            // The particles begin at the top of a cell, and those at a side below it.
            let step = match leak {
                Face::Up => IVec3::ZERO,
                side => side.normal() - IVec3::Y,
            };
            Plume {
                block,
                at: BlockPos(pos.0 + step),
                density: Density::Flames,
            }
        } else {
            /// So many layers let the smoke through, and nobody covers a kiln with more.
            const COVER: usize = 4;
            let solid = |at: &BlockPos| {
                let cell = terrain.cell(*at);
                cell.is_some_and(|cell| blocks.stops_rain(cell.block))
            };
            let roof = Charring::roof(pos, blocks, |at| terrain.cell(at));
            let layers = std::iter::successors(roof, |at| {
                Some(BlockPos(at.0 + IVec3::Y)).filter(solid)
            });
            Plume {
                block,
                at: layers.take(COVER).last().unwrap_or(pos),
                density: match stage {
                    CharStage::Open | CharStage::Raw => Density::Smoke,
                    CharStage::Ripe | CharStage::Late => Density::Haze,
                },
            }
        };
        Alight([Some(plume), None])
    }

    /// Find the blocks whose particles a pit shows: its own, or those of a pot that cooks.
    ///
    /// The flames would come out of the water in the pot above them, so only the embers in
    /// the picture of the pit glow on.
    fn active(&self, block: BlockId, pit: &FirePit, lit: BlockId) -> Alight {
        let cooks = match pit.top {
            _ if block != lit => None,
            // It has a time only if it holds the right things.
            Some(PitTop::Pot(Pot::Raw { cooked_hours, .. })) => {
                self.pot.filter(|_| cooked_hours.is_some())
            },
            Some(PitTop::Pot(Pot::Brine { .. })) => self.brine,
            _ => None,
        };
        let covered = matches!(pit.top, Some(PitTop::Pot(_)));
        let shown = [(!covered).then_some(block), cooks];
        Alight(shown.map(|block| {
            let block = block.filter(|id| self.kinds.contains_key(id))?;
            Some(Plume {
                block,
                at: pit.pos,
                density: Density::Flames,
            })
        }))
    }

    /// Start the particles of every fire that burns nearby, once per fire.
    fn sync(
        mut commands: Commands<'_, '_>,
        (flames, rules): (Res<'_, Self>, Res<'_, ClientFire>),
        (assets, content): (Res<'_, ClientAssets>, Res<'_, ClientContent>),
        terrain: TerrainQuery<'_>,
        camera: Single<'_, '_, &CameraView>,
        fires: Query<'_, '_, (Entity, Ref<'_, FirePit>, Option<&Alight>)>,
    ) {
        // Where the smoke of a kiln comes out only depends on the terrain and on its pile.
        let still = !terrain.chunks.is_changed();
        for (fire, pit, shown) in &fires {
            let away = camera.eye().distance(Emitter::middle(pit.pos));
            let near = away < f64::from(Self::RANGE);
            if near && still && !pit.is_changed() && shown.is_some() {
                continue;
            }
            let next = near
                .then(|| terrain.cell(pit.pos))
                .flatten()
                .map(|cell| match pit.pile {
                    Some(pile) if rules.content.smoulders(cell.block) => {
                        let blocks = &content.0.blocks;
                        Self::kiln(cell.block, pit.pos, pile, &terrain, blocks)
                    },
                    _ => flames.active(cell.block, &pit, rules.content.pit.lit),
                })
                .unwrap_or_default();
            let shown = shown.copied().unwrap_or_default();
            if next == shown {
                continue;
            }
            if next == Alight::default() {
                commands.entity(fire).remove::<Alight>();
                continue;
            }
            // The pot stands on the logs, and its steam rises in front of the flames.
            let steps = [DVec3::ZERO, rules.standing()];
            flames.kindle(&mut commands, &assets, fire, (shown, next), steps);
        }
    }

    /// Show the particles of a fire that it has not shown before. They end with it.
    fn kindle(
        &self,
        commands: &mut Commands<'_, '_>,
        assets: &ClientAssets,
        fire: Entity,
        (shown, next): (Alight, Alight),
        steps: [DVec3; 2],
    ) {
        commands.entity(fire).insert(next);
        // All particles of a fire flicker together, but no two fires do.
        let phase = (
            ParticleSheet::PHASE.to_owned(),
            (fastrand::f32() * 100.).into(),
        );
        let kinds = next.0.into_iter().zip(steps).flat_map(|(it, step)| {
            let kinds = it
                .and_then(|plume| Some((plume, self.kinds.get(&plume.block)?)));
            kinds.into_iter().flat_map(move |(plume, kinds)| {
                let at = plume.at.0.as_dvec3() + step;
                // Only smoke takes the light around it.
                let all = plume.density == Density::Flames;
                let kinds = kinds.iter().filter(move |it| all || it.lit);
                kinds.map(move |kind| (plume, at, kind))
            })
        });
        for (order, (plume, place, kind)) in kinds.enumerate() {
            if shown.0.contains(&Some(plume)) {
                continue;
            }
            commands.spawn((
                DespawnOnExit(AppState::Session),
                Emitter::builder()
                    .fire(fire)
                    .plume(plume)
                    .pos(plume.at)
                    .place(place)
                    .order(order as f32)
                    .lit(kind.lit)
                    .life(kind.life)
                    .build(),
                ParticleEffect::new(kind.effect.clone()),
                EffectMaterial {
                    images: vec![assets.particles.image.clone()],
                },
                EffectProperties::default().with_properties([phase.clone()]),
            ));
        }
    }

    /// Let smoke rise wherever a belt slips nearby. The pulley that stands upright lends it to
    /// all of them.
    fn rub(
        mut commands: Commands<'_, '_>,
        (flames, assets): (Res<'_, Self>, Res<'_, ClientAssets>),
        shafts: Res<'_, Shafts>,
        camera: Single<'_, '_, &CameraView>,
        mut rubbing: Local<'_, HashMap<BlockPos, Entity>>,
        mut slipping: Local<'_, HashSet<BlockPos>>,
    ) {
        let Some(block) = flames.pulley else { return };
        let near = |pos: &BlockPos| {
            let away = camera.eye().distance(Emitter::middle(*pos));
            away < f64::from(Self::RANGE)
        };
        slipping.clear();
        slipping.extend(shafts.slipping().filter(near));
        rubbing.retain(|pos, fire| {
            let stays = slipping.contains(pos);
            if !stays {
                // It is gone already if the session has ended in between.
                commands.entity(*fire).try_despawn();
            }
            stays
        });
        for &at in &*slipping {
            rubbing.entry(at).or_insert_with(|| {
                let fire = commands.spawn(DespawnOnExit(AppState::Session));
                let fire = fire.id();
                let density = Density::Smoke;
                let plume = Some(Plume { block, at, density });
                let news = (Alight::default(), Alight([plume, None]));
                let steps = [DVec3::ZERO; 2];
                flames.kindle(&mut commands, &assets, fire, news, steps);
                fire
            });
        }
    }
}

/// How much comes out of a fire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Density {
    /// Everything that the file of the block has.
    Flames,
    /// Only its smoke, or only little of that.
    Smoke,
    Haze,
}

/// The particles of one block at one place.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Plume {
    block: BlockId,
    at: BlockPos,
    density: Density,
}

/// Marks a fire that shows particles, together with the blocks they belong to.
#[derive(Component, Clone, Copy, Default, PartialEq)]
struct Alight([Option<Plume>; 2]);

/// One kind of particle over one fire.
#[derive(Component, TypedBuilder)]
struct Emitter {
    /// The fire and what it shows. Without them no new particles appear.
    fire: Entity,
    plume: Plume,
    pos: BlockPos,
    /// The corner that the effect counts from.
    place: DVec3,
    /// Later kinds are painted over earlier ones.
    order: f32,
    lit: bool,
    /// How long the last particles outlive their fire.
    life: f32,
}

/// The camera of the world with the haze in front of it.
type FlameCamera<'w, 's> = Single<
    'w,
    's,
    (
        &'static CameraView,
        &'static Transform,
        &'static DistanceFog,
    ),
    (With<WorldCamera>, Without<Emitter>),
>;

/// Everything besides the fire itself that decides how its particles look.
#[derive(SystemParam)]
struct FlameView<'w, 's> {
    camera: FlameCamera<'w, 's>,
    origin: Res<'w, RenderOrigin>,
    light: Res<'w, ClientLight>,
    lightmap: Res<'w, Lightmap>,
    wind: Res<'w, LocalWind>,
}

/// What all particles of one fire have in common.
#[derive(Clone, Copy)]
struct Air {
    /// The light on the smoke.
    light: Vec3,
    fade: f32,
    wind: Vec3,
}

impl FlameView<'_, '_> {
    /// Look up everything around a fire at once.
    fn air(&self, pos: BlockPos) -> Air {
        Air {
            light: self.light(pos),
            fade: self.fade(Emitter::middle(pos)),
            wind: self.breeze(pos),
        }
    }

    /// Let a fire vanish in the haze like the terrain, and at the end of the range.
    fn fade(&self, place: DVec3) -> f32 {
        let (view, _, fog) = *self.camera;
        let away = view.eye().distance(place) as f32;
        let clear = match fog.falloff {
            FogFalloff::Linear { start, end } => (end - away) / (end - start),
            _ => 1.,
        };
        clear
            .min((Flames::RANGE - away) / Flames::FADE)
            .clamp(0., 1.)
    }

    /// Tell how the air moves above a fire, which is slower than high over open land. The
    /// steps are too small to see, but spare the effects a write in most frames.
    fn breeze(&self, pos: BlockPos) -> Vec3 {
        /// The part of the wind that is left between plants and walls.
        const LOW: f32 = 0.4;
        /// Steps in one block per second.
        const STEPS: f32 = 32.;
        let above = BlockPos(pos.0 + IVec3::Y);
        let sky = self.light.sample(above).sky();
        let wind = self.wind.0.velocity(Emitter::middle(pos).xz());
        let wind = wind * (LOW * Wind::exposure(sky));
        let wind = (wind * STEPS).round() / STEPS;
        Vec3::new(wind.x, 0., wind.y)
    }

    /// Find the light that falls on the smoke above a fire.
    fn light(&self, pos: BlockPos) -> Vec3 {
        let above = BlockPos(pos.0 + IVec3::Y);
        self.lightmap.shine(self.light.sample(above))
    }
}

impl Emitter {
    /// Transparent things are painted from far to near, so each kind of a fire comes
    /// this much closer than the one below it.
    const STEP: f32 = 0.002;

    /// Judge the distance of a fire by its middle.
    fn middle(pos: BlockPos) -> DVec3 {
        pos.0.as_dvec3() + 0.5
    }

    /// Follow the view and the light, and let the last particles finish.
    fn animate(
        mut commands: Commands<'_, '_>,
        time: Res<'_, Time>,
        view: FlameView<'_, '_>,
        fires: Query<'_, '_, &Alight>,
        mut airs: Local<'_, HashMap<BlockPos, Air>>,
        mut emitters: Query<
            '_,
            '_,
            (
                Entity,
                &mut Self,
                &mut Transform,
                &mut EffectProperties,
                Option<&mut EffectSpawner>,
            ),
        >,
    ) {
        let (_, camera, _) = *view.camera;
        airs.clear();
        for (entity, mut emitter, mut transform, properties, spawner) in
            &mut emitters
        {
            let fire = fires.get(emitter.fire);
            if !fire.is_ok_and(|fire| fire.0.contains(&Some(emitter.plume))) {
                // A fire that comes back starts over with new emitters.
                emitter.fire = Entity::PLACEHOLDER;
                emitter.life -= time.delta_secs();
                if emitter.life <= 0. {
                    commands.entity(entity).despawn();
                    continue;
                }
                if let Some(mut spawner) = spawner {
                    spawner.active = false;
                }
            }
            let place = view.origin.relative(emitter.place);
            let nearer = camera.back() * (emitter.order * Self::STEP);
            transform.set_if_neq(Transform::from_translation(place + nearer));
            // The kinds of a fire share its air.
            let air = airs
                .entry(emitter.pos)
                .or_insert_with(|| view.air(emitter.pos));
            let light = if emitter.lit { air.light } else { Vec3::ONE };
            /// The share of the smoke that a kiln with finished charcoal gives off.
            const HAZE: f32 = 0.35;
            let thin = emitter.plume.density == Density::Haze;
            let light = light.extend(if thin { HAZE } else { 1. }) * air.fade;
            let properties = EffectProperties::set_if_changed(
                properties,
                ParticleSheet::LIGHT,
                light.into(),
            );
            EffectProperties::set_if_changed(
                properties,
                ParticleSheet::WIND,
                air.wind.into(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientChunks, Motion, tests::Harness};
    use bevy::{ecs::system::RunSystemOnce, time::TimeUpdateStrategy};
    use bevy_hanabi::SpawnerSettings;
    use std::time::Duration;
    use voxelith_core::ColumnPos;
    use voxelith_core::{ChunkPos, ChunkStorage};

    /// The block that `Harness::block` places, a few steps in front of the player.
    const PIT: BlockPos = BlockPos(IVec3::new(3, 164, 37));

    impl Harness {
        /// Light a fire near the player, in an app that never draws it.
        fn fire(code: &str) -> (Self, Entity) {
            let mut app = Self::stores();
            app.init_asset::<EffectAsset>().add_plugins(FlamePlugin);
            let mut session = Self::bundled_in(app, None);
            let id = session.id(code);
            session.block(ChunkPos(PIT.chunk().0), id);
            let pit = FirePit::builder().pos(PIT).fuel_minutes(60).build();
            let fire = session.0.world_mut().spawn(pit).id();
            session.light(ColumnPos::new(0, 1));
            // Nothing sets the haze without the sky, so clear the view.
            let world = session.0.world_mut();
            let mut fog = world.query::<&mut DistanceFog>();
            fog.single_mut(world).unwrap().falloff = FogFalloff::Linear {
                start: 100.,
                end: 120.,
            };
            session.0.update();
            (session, fire)
        }

        /// Look up a block of the shipped pack.
        fn id(&self, code: &str) -> BlockId {
            let content = &self.0.world().resource::<ClientContent>().0;
            content.blocks.id(code).expect(code)
        }

        /// Let this much time pass in one frame.
        fn pass(&mut self, millis: u64) {
            let step = Duration::from_millis(millis);
            let strategy = TimeUpdateStrategy::ManualDuration(step);
            self.0.insert_resource(strategy);
            self.0.update();
            let still = TimeUpdateStrategy::ManualDuration(Duration::ZERO);
            self.0.insert_resource(still);
        }

        /// List the emitters from the bottom to the top.
        fn emitters(&mut self) -> Vec<(Entity, bool, Vec3, EffectProperties)> {
            let world = self.0.world_mut();
            let mut found: Vec<_> = world
                .query::<(Entity, &Emitter, &Transform, &EffectProperties)>()
                .iter(world)
                .map(|(entity, emitter, place, properties)| {
                    let place = place.translation;
                    let shown =
                        (entity, emitter.lit, place, properties.clone());
                    (emitter.order, shown)
                })
                .collect();
            found.sort_by(|a, b| a.0.total_cmp(&b.0));
            found.into_iter().map(|(_, shown)| shown).collect()
        }
    }

    /// Smoke, two kinds of flames and sparks stand over the pit, each a little closer.
    #[test]
    fn a_fire_shows_its_particles_in_order() {
        let (mut session, _) = Harness::fire("base:fire-pit-lit");
        let emitters = session.emitters();
        let lit: Vec<_> = emitters.iter().map(|shown| shown.1).collect();
        assert_eq!(lit, [true, false, false, false]);
        let world = session.0.world();
        let sheet = world.resource::<ClientAssets>().particles.image.clone();
        let origin = world.resource::<RenderOrigin>();
        let corner = origin.relative(PIT.0.as_dvec3());
        let mut depth = f32::INFINITY;
        let phase = emitters[0].3.get_stored(ParticleSheet::PHASE).unwrap();
        let world = session.0.world_mut();
        let mut cameras =
            world.query_filtered::<&Transform, With<WorldCamera>>();
        let camera = *cameras.single(world).unwrap();
        let world = session.0.world();
        for (entity, _, place, properties) in &emitters {
            assert!(place.distance(corner) < 0.01);
            let next = (place - camera.translation).dot(*camera.forward());
            assert!(next < depth - 0.001, "{next} after {depth}");
            depth = next;
            let material = world.get::<EffectMaterial>(*entity).unwrap();
            assert_eq!(material.images, std::slice::from_ref(&sheet));
            // One gust moves everything that belongs to one fire.
            assert_eq!(
                properties.get_stored(ParticleSheet::PHASE),
                Some(phase)
            );
        }
    }

    /// The flames of a pile come out where the terrain opens, and leave as soon as it closes,
    /// although nothing else has changed. Nobody looks at it again meanwhile.
    #[test]
    fn a_leak_follows_the_terrain() {
        let (mut session, fire) = Harness::fire("base:firewood-pile-lit");
        let [pile, earth, air] =
            ["base:firewood-pile-lit", "base:rammed-earth", "core:air"]
                .map(|code| session.id(code));
        let world = session.0.world_mut();
        let state = Smoulder::builder().logs(32).build();
        world.get_mut::<FirePit>(fire).unwrap().pile = Some(state);
        let above = BlockPos(PIT.0 + IVec3::Y);
        let shown = |session: &mut Harness| {
            session.0.update();
            let world = session.0.world();
            let alight = world.entity(fire).get_ref::<Alight>().unwrap();
            let tick = alight.last_changed();
            (alight.0[0].unwrap(), tick)
        };
        // Nothing but air is around it at first.
        for side in Face::ALL.map(Face::normal) {
            let block = if side == IVec3::Y { air } else { earth };
            let edit = Harness::edit(BlockPos(PIT.0 + side), block);
            session.0.world_mut().write_message(edit);
        }
        let (open, tick) = shown(&mut session);
        assert_eq!((open.block, open.at), (pile, PIT));
        assert_eq!(open.density, Density::Flames);
        assert_eq!(shown(&mut session).1, tick);
        for (lid, density, at) in
            [(earth, Density::Smoke, above), (air, Density::Flames, PIT)]
        {
            let edit = Harness::edit(above, lid);
            session.0.world_mut().write_message(edit);
            let (plume, _) = shown(&mut session);
            assert_eq!((plume.density, plume.at), (density, at));
        }
    }

    /// Print what a frame costs beside so many kilns that burn quietly.
    #[test]
    #[ignore = "a measurement for release builds"]
    fn measure_quiet_kilns() {
        let (mut session, _) = Harness::fire("base:firewood-pile-lit");
        let [pile, earth] = ["base:firewood-pile-lit", "base:rammed-earth"]
            .map(|code| session.id(code));
        // Buried in the ground, like people build them.
        let ground = ChunkStorage::Uniform(earth);
        let ground = Harness::layer(PIT.chunk(), ground);
        session.0.world_mut().write_message(ground);
        let state = Smoulder::builder().logs(32).open(false).build();
        for place in 0..256 {
            let step = IVec3::new(place % 16, 0, place / 16);
            let pos = BlockPos(PIT.0 + step);
            let world = session.0.world_mut();
            world.write_message(Harness::edit(pos, pile));
            let pit = FirePit::builder().pos(pos).fuel_minutes(0);
            world.spawn(pit.pile(Some(state)).build());
        }
        session.0.update();
        let world = session.0.world_mut();
        assert!(world.query::<&Alight>().iter(world).count() >= 256);
        let sync = world.register_system(Flames::sync);
        // Whenever the terrain changes, somebody has to look at all of them.
        for (scene, changes) in [("quiet", false), ("new terrain", true)] {
            let frames = (0..200).map(|_| {
                if changes {
                    world.resource_mut::<ClientChunks>().set_changed();
                }
                let start = std::time::Instant::now();
                world.run_system(sync).unwrap();
                start.elapsed()
            });
            println!("256 kilns, {scene}: {:?}", frames.min().unwrap());
        }
    }

    /// Steam rises from water that cooks, fresh or salt, and hides the fire below it.
    #[test]
    fn only_a_cooking_pot_steams() {
        let raw = |cooked_hours| Pot::Raw {
            slots: [None; Pot::SLOTS],
            cooked_hours,
        };
        for (block, pot, steams) in [
            ("base:fire-pit-lit", raw(Some(0.)), true),
            ("base:fire-pit-lit", raw(None), false),
            ("base:fire-pit", raw(Some(0.5)), false),
            ("base:fire-pit-lit", Pot::Brine { cooked_hours: 0. }, true),
            ("base:fire-pit", Pot::Brine { cooked_hours: 0.5 }, false),
            ("base:fire-pit-lit", Pot::Empty, false),
        ] {
            let (mut session, fire) = Harness::fire(block);
            let mut pits = session.0.world_mut().query::<&mut FirePit>();
            let mut pit = pits.get_mut(session.0.world_mut(), fire).unwrap();
            pit.top = Some(PitTop::Pot(pot));
            session.0.update();
            session.0.update();
            let world = session.0.world();
            let shown = world.get::<Alight>(fire).map(|alight| alight.0);
            let steam = shown.is_some_and(|shown| shown[1].is_some());
            assert_eq!(steam, steams, "{block} {pot:?}");
        }
    }

    /// Smoke takes on the light above the fire, and flames keep their own.
    #[test]
    fn only_smoke_depends_on_the_light() {
        let (mut session, _) = Harness::fire("base:kiln-lit");
        let world = session.0.world_mut();
        // Right above a light of 15 under the open sky.
        let above = BlockPos(PIT.0 + IVec3::Y);
        assert_eq!(
            world.resource::<ClientLight>().sample(above),
            voxelith_light::PackedLight(0xef)
        );
        let mut lightmap = world.resource_mut::<Lightmap>();
        lightmap.0 = [Vec4::ZERO; 256];
        lightmap.0[15 * 16 + 14] = Vec4::new(1., 0.5, 0., 1.);
        world.run_system_once(Emitter::animate).unwrap();
        let smoke = Color::srgb(1., 0.5, 0.).to_linear().to_vec4();
        let emitters = session.emitters();
        for (light, shown) in [smoke, Vec4::ONE, Vec4::ONE, Vec4::ONE]
            .into_iter()
            .zip(&emitters)
        {
            let stored = shown.3.get_stored(ParticleSheet::LIGHT);
            assert_eq!(stored, Some(light.into()));
        }
        assert_eq!(emitters.len(), 4);
    }

    /// The last particles finish, whichever way a fire ends, and a new one starts over.
    #[test]
    fn particles_outlive_their_fire() {
        for unload in [false, true] {
            let (mut session, fire) = Harness::fire("base:fire-pit-lit");
            let emitters = session.emitters();
            let entities: Vec<_> =
                emitters.iter().map(|shown| shown.0).collect();
            for &entity in &entities {
                // The library adds these once it runs.
                let spawner = SpawnerSettings::rate(1f32.into());
                let spawner = EffectSpawner::new(&spawner);
                session.0.world_mut().entity_mut(entity).insert(spawner);
            }
            let spawning = |session: &Harness| {
                let world = session.0.world();
                let live = entities.iter().filter(|&&entity| {
                    world.get::<EffectSpawner>(entity).is_some_and(|s| s.active)
                });
                live.count()
            };
            // A fire that burns on keeps its emitters longer than any particle lives.
            for _ in 0..12 {
                session.pass(250);
            }
            assert_eq!(spawning(&session), 4);
            let [out, lit] = ["base:fire-pit", "base:fire-pit-lit"]
                .map(|code| session.id(code));
            let world = session.0.world_mut();
            if unload {
                world.despawn(fire);
            } else {
                world.write_message(Harness::edit(PIT, out));
            }
            session.0.update();
            assert_eq!(spawning(&session), 0);
            // Cores live for 0.54 seconds, tongues 0.82, sparks 1.15 and smoke 2.7.
            for (passed, left) in
                [(500, 4), (250, 3), (250, 2), (250, 1), (1250, 1), (250, 0)]
            {
                for _ in 0..passed / 250 {
                    session.pass(250);
                }
                assert_eq!(
                    session.emitters().len(),
                    left,
                    "after {passed} more"
                );
            }
            if !unload {
                let lit = Harness::edit(PIT, lit);
                session.0.world_mut().write_message(lit);
                session.0.update();
                assert_eq!(session.emitters().len(), 4);
            }
        }
    }

    /// A pot covers the flames, and steams above the logs while it cooks.
    #[test]
    fn a_cooking_pot_steams() {
        let (mut session, fire) = Harness::fire("base:fire-pit-lit");
        let out = session.id("base:fire-pit");
        let ground = session.emitters()[0].2;
        let raw = |cooked_hours| Pot::Raw {
            slots: [None; Pot::SLOTS],
            cooked_hours,
        };
        let mut steam = None;
        for (pot, steams) in
            [None, Some(0.1), Some(0.2)].map(|it| (raw(it), it.is_some()))
        {
            let world = session.0.world_mut();
            world.get_mut::<FirePit>(fire).unwrap().top =
                Some(PitTop::Pot(pot));
            // The last flames burn down first.
            for _ in 0..12 {
                session.pass(250);
            }
            let shown = session.emitters();
            assert_eq!(shown.len(), usize::from(steams), "{pot:?}");
            if let Some(last) = shown.first() {
                let rise = last.2 - ground;
                assert!((rise - Vec3::Y * 7. / 16.).length() < 0.02);
                // It does not start again with every minute.
                assert_eq!(*steam.get_or_insert(last.0), last.0);
            }
        }
        // A cold pot keeps its time, but gives off no steam.
        session.0.world_mut().write_message(Harness::edit(PIT, out));
        for _ in 0..12 {
            session.pass(250);
        }
        assert!(session.emitters().is_empty());
    }

    /// Fires far away cost nothing, and come back with the player.
    #[test]
    fn distant_fires_show_no_particles() {
        let (mut session, _) = Harness::fire("base:fire-pit-lit");
        let home = session.0.world().resource::<Motion>().pose.position;
        for (away, shown) in [(0., 4), (70., 0), (50., 4), (0., 4)] {
            let place = home + DVec3::Y * away;
            let world = session.0.world_mut();
            let mut pose = Harness::pose();
            pose.position = place;
            *world.resource_mut::<Motion>() = Motion::from(pose);
            for _ in 0..13 {
                session.pass(250);
            }
            assert_eq!(session.emitters().len(), shown, "{away} blocks away");
        }
        // A quick return finds new particles, and the old ones still finish.
        for (away, frames, shown) in [(70., 1, 4), (0., 1, 8), (0., 12, 4)] {
            let world = session.0.world_mut();
            let mut motion = world.resource_mut::<Motion>();
            motion.pose.position = home + DVec3::Y * away;
            for _ in 0..frames {
                session.pass(250);
            }
            assert_eq!(session.emitters().len(), shown, "{away} {frames}");
        }
    }

    /// A fire vanishes with the terrain in the haze, or at the end of the range.
    #[test]
    fn fires_fade_with_the_distance() {
        let (mut session, _) = Harness::fire("base:fire-pit-lit");
        let world = session.0.world_mut();
        let mut camera =
            world.query_filtered::<(&CameraView, &mut DistanceFog), ()>();
        for (start, end, away, expected) in [
            (20., 40., 10., 1.),
            (20., 40., 30., 0.5),
            (20., 40., 45., 0.),
            // Water is hazy right before the eyes.
            (-8., 24., 0., 0.75),
            (200., 220., 47., 1.),
            (200., 220., 56., 0.5),
            (200., 220., 64., 0.),
        ] {
            let (view, mut fog) = camera.single_mut(world).unwrap();
            fog.falloff = FogFalloff::Linear { start, end };
            let place = view.eye() + DVec3::X * away;
            let fade = world
                .run_system_once(move |view: FlameView<'_, '_>| {
                    view.fade(place)
                })
                .unwrap();
            assert!((fade - expected).abs() < 1e-3, "{away}: {fade}");
        }
    }

    /// All kinds of a fire share one wind, and a breath of air writes nothing.
    #[test]
    fn one_wind_moves_a_whole_fire() {
        let (mut session, _) = Harness::fire("base:fire-pit-lit");
        let world = session.0.world_mut();
        world.resource_mut::<LocalWind>().0.strength = 0.5;
        world.run_system_cached(Emitter::animate).unwrap();
        let winds = |session: &mut Harness| {
            let emitters = session.emitters();
            let winds = emitters
                .iter()
                .map(|shown| shown.3.get_stored(ParticleSheet::WIND).unwrap());
            winds.collect::<Vec<_>>()
        };
        let before = winds(&mut session);
        assert_ne!(before[0], Vec3::ZERO.into());
        assert!(before.iter().all(|wind| *wind == before[0]));
        for (strength, changes) in [(0.5001, false), (0.7, true)] {
            let world = session.0.world_mut();
            world.clear_trackers();
            world.resource_mut::<LocalWind>().0.strength = strength;
            world.run_system_cached(Emitter::animate).unwrap();
            let mut written = world.query::<Ref<'_, EffectProperties>>();
            let written = written.iter(world).filter(|it| it.is_changed());
            assert_eq!(written.count(), if changes { 4 } else { 0 });
            assert_eq!(winds(&mut session) != before, changes, "{strength}");
        }
    }
}
