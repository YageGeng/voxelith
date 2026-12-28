//! Render replicated pickups using the terrain atlas, lightmap and floating origin.
use std::{collections::HashMap, f32::consts::TAU, mem};

use crate::session::SessionResources;
use bevy::{ecs::system::SystemParam, math::DVec3, mesh::MeshTag, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockPos, BlockShape, Content, DisplayScale, Gear, ItemDef, ItemGrip,
    ItemId, RenderLayer, ShapeBox, WeaponDef,
};
use voxelith_mesh::{ChunkMeshData, ChunkMeshes, ColumnTints};
use voxelith_protocol::{DroppedItem, ItemHeading, ItemPosition};
use voxelith_server::ServerPlugin;

use crate::{
    ClientLight, ClientSet, ClientState,
    atlas::{AtlasLayout, BlockTables},
    avatar::{Hand, Side},
    render::{RenderOrigin, Terrain},
};

pub(crate) struct ItemPlugin;

impl Plugin for ItemPlugin {
    /// Attach after lighting and animate after deferred mesh insertion, including on spawn.
    fn build(&self, app: &mut App) {
        app.session_cleanup::<ItemVisuals>().add_systems(
            Update,
            (ItemRenderer::attach, ItemVisuals::animate)
                .chain()
                .after(ClientSet::Present)
                .run_if(in_state(ClientState::Playing)),
        );
    }
}

/// Reuse immutable geometry across all replicas of the same item, in whatever light.
#[derive(Resource)]
pub(crate) struct ItemVisuals {
    shapes: HashMap<ItemLook, ItemShape>,
    // Left-handed geometry needs its own winding, but both views share each upload.
    meshes: HashMap<(ItemLook, Side), ItemLayers<Handle<Mesh>>>,
}

/// An item and how far it is drawn, since a bow bends with its string.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ItemLook {
    pub(crate) item: ItemId,
    /// Zero for the item at rest, and then one for each of its models from slack to full, or
    /// the float of a rod.
    stage: usize,
}

impl From<ItemId> for ItemLook {
    /// Most things look the same all the time.
    fn from(item: ItemId) -> Self {
        Self { item, stage: 0 }
    }
}

impl ItemLook {
    /// Pick the float of a rod instead of the rod itself.
    pub(crate) fn float(rod: ItemId) -> Self {
        Self {
            item: rod,
            stage: 1,
        }
    }

    /// Bend a bow only as far as two short arms can hold it between them.
    pub(crate) fn at_arms_length(self) -> Self {
        let stage = self.stage.min(1);
        Self { stage, ..self }
    }

    /// Pick one of this many models. Only a full draw shows the last one.
    pub(crate) fn drawn(item: ItemId, models: usize, power: f32) -> Self {
        let stage = if power >= 1. {
            models
        } else {
            let bent = power * models.saturating_sub(1) as f32;
            #[expect(clippy::cast_sign_loss, reason = "no power is negative")]
            let bent = bent as usize;
            models.min(1 + bent)
        };
        Self { item, stage }
    }
}

/// How a hand holds an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Grip {
    Palm,
    Handle,
    /// By the middle of the limbs, across the thigh.
    Bow,
    /// The same bow upright in an outstretched arm, with the string towards the body.
    Drawn,
    /// By the thick end of something long that points ahead.
    Rod,
    /// By the bar on its back.
    Shield,
}

/// The geometry of an item with everything that places it in a hand or in the world.
#[derive(TypedBuilder)]
struct ItemShape {
    model: ChunkMeshes,
    frame: Frame,
    grip: Grip,
    /// The point that the hand holds, in the units of the uploaded mesh.
    anchor: Vec3,
    /// Where a cord leaves the item, in the same units: the middle of the string of a bow,
    /// and the highest point of everything else, such as a rod or a coil of rope.
    cord: Vec3,
    /// The factors that give the uploaded mesh its size in blocks.
    size: Vec3,
    /// Corrects the size for each place.
    scale: DisplayScale,
}

/// Where a model lies in its cell.
///
/// The uploaded mesh stands on the origin, and its longest edge measures one, unless the
/// model is tiny.
#[derive(Clone, Copy)]
struct Frame {
    /// The middle of the bottom, in blocks above the corner of the cell.
    base: Vec3,
    /// All edges, in blocks.
    edges: Vec3,
    /// The length that measures one in the uploaded mesh, in blocks.
    unit: f32,
}

// Align the cached handles and each replica's children with the terrain material slots.
type ItemLayers<T> = [Option<T>; RenderLayer::ALL.len()];

/// Keep motion and inherited visibility on the replica after moving its meshes to children.
#[derive(Component, TypedBuilder)]
#[require(Transform, Visibility)]
struct ItemMesh {
    look: ItemLook,
    /// The hand that holds it, unless it lies in the world.
    #[builder(default)]
    hand: Option<Hand>,
    level: u8,
    layers: ItemLayers<Entity>,
}

// Only the source of the item ID differs between pickups and resting items.
type ItemSource = AnyOf<(&'static DroppedItem, &'static RestingItem)>;

/// An item that lies still in the world, such as the food on a rack, for nobody to pick up.
#[derive(Component, PartialEq)]
pub(crate) struct RestingItem {
    pub item: ItemId,
    pub place: RestingPlace,
}

/// How much room a resting item has.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum RestingPlace {
    /// It fills the cell around its position like the block itself.
    Cell,
    /// It lies on the floor of a pickup box in the size of an item.
    Open,
    /// The same between two walls this far apart, so that it may have to shrink.
    Between(f32),
}

// Everything that decides where an item in the world appears.
type ShownItem = (
    Entity,
    &'static ItemMesh,
    &'static ItemPosition,
    Option<&'static RestingItem>,
    Option<&'static ItemHeading>,
    Option<&'static mut Trail>,
    &'static mut Transform,
);

/// Where a thrown weapon appears, which follows the server without its steps of a tick.
#[derive(Component)]
struct Trail {
    shown: DVec3,
    /// Where the server last had it, and how fast it has to go there.
    goal: DVec3,
    speed: f64,
}

impl From<DVec3> for Trail {
    /// Appear at once where it is.
    fn from(place: DVec3) -> Self {
        Self {
            shown: place,
            goal: place,
            speed: 0.,
        }
    }
}

impl Trail {
    // Its tip goes this far into the surface that its small collision box touches.
    const DEPTH: f32 = 0.1;

    /// Catch up with the server within a tick, but never faster than needed.
    fn follow(&mut self, pos: DVec3, dt: f32) {
        if self.goal != pos {
            self.goal = pos;
            // The way left shrinks with every frame, but the speed has to last until then.
            let way = self.shown.distance(pos);
            self.speed = f64::from(WeaponDef::THROW_SPEED)
                .max(way / ServerPlugin::TICK.as_secs_f64());
        }
        self.shown = self.shown.move_towards(pos, self.speed * f64::from(dt));
    }

    /// Lay the shaft along its flight, with the tip just inside whatever stopped it.
    ///
    /// Returns the middle and the turn of the cell of its model.
    fn place(&self, heading: Vec3, origin: &RenderOrigin) -> (Vec3, Quat) {
        let back = 0.5 - ItemShape::FLOOR - Self::DEPTH;
        let center = origin.relative(self.shown) - heading * back;
        (center, Quat::from_rotation_arc(Vec3::Y, heading))
    }
}

impl ItemVisuals {
    // Seconds per full pickup turn and per bob cycle; both divide Bevy's
    // 3600 s wrap period so the wrapped clock never causes a visible jump.
    const SPIN_PERIOD: f32 = 6.;
    const BOB_PERIOD: f32 = 3.;
    // How far an item bobs up and down from the middle, as a share of its size.
    const BOB: f32 = 0.1;
    // Depths in blocks, two texels for a whole picture and one for a single stalk.
    const PICTURE: f32 = 1. / 16.;
    const STALK: f32 = 1. / 32.;

    /// Resolve isolated models and thick pictures once per negotiated item table.
    pub(crate) fn new(
        content: &Content,
        atlas: &AtlasLayout,
        tables: &BlockTables,
    ) -> Self {
        // Use the same neutral climate and terrain geometry as the baked icons.
        let tints = ColumnTints::neutral(content.blocks.colormaps());
        // Pictures and cards have no body of their own.
        let thicken = |model: &mut ChunkMeshes, depth| {
            let pictures = mem::take(&mut model[RenderLayer::Foliage]);
            model[RenderLayer::Cutout] = atlas.thicken(&pictures, depth);
        };
        let mut shapes = HashMap::new();
        for (item, def) in content.items.iter() {
            // A flat UI override must never replace a world model, including the torch.
            // Icons, plants and the cards of a model would vanish when seen from
            // the side, so each case also names their depth.
            let (mut model, shape, depth) = if let Some(model) = &def.model {
                let mesh = ChunkMeshes::of_item(model, |path| atlas.uv(path));
                (mesh, Some(&model.shape), Some(Self::STALK))
            } else if let Some(block) = def.block {
                let mesh = ChunkMeshes::of_block(block, &tables.blocks, &tints);
                let def =
                    content.blocks.def(block).expect("registered block item");
                // The spines of a cactus stay flat, as in the world.
                let depth = def.shape.is_plant().then_some(Self::PICTURE);
                (mesh, Some(&def.shape), depth)
            } else {
                let mut mesh = ChunkMeshes::default();
                mesh[RenderLayer::Foliage] = atlas.uv(&def.texture).into();
                (mesh, None, Some(Self::PICTURE))
            };
            if let Some(depth) = depth {
                thicken(&mut model, depth);
            }
            let mut frame = Frame::new(&model, depth.is_some());
            // A drawn bow stays in the same hand, so it only needs its other models. They
            // share one frame, which keeps the bow from shrinking while its limbs bend.
            let drawn: Vec<_> = def
                .gear()
                .map_or(&[][..], Gear::drawn)
                .iter()
                .map(|stage| {
                    let mut mesh =
                        ChunkMeshes::of_item(stage, |path| atlas.uv(path));
                    thicken(&mut mesh, Self::STALK);
                    frame.fit(&mesh);
                    (mesh, Some(&stage.shape))
                })
                .collect();
            let looks = std::iter::once((model, shape)).chain(drawn);
            for (stage, (model, shape)) in looks.enumerate() {
                let mut shape = ItemShape::new(def, model, shape, frame);
                if stage > 0 {
                    shape.grip = Grip::Drawn;
                }
                shapes.insert(ItemLook { item, stage }, shape);
            }
            // The float is a thing of its own, however long the rod is.
            if let Some(float) = def.gear().and_then(Gear::float) {
                let mut mesh =
                    ChunkMeshes::of_item(float, |path| atlas.uv(path));
                thicken(&mut mesh, Self::STALK);
                let frame = Frame::new(&mesh, true);
                let shape =
                    ItemShape::new(def, mesh, Some(&float.shape), frame);
                shapes.insert(ItemLook::float(item), shape);
            }
        }
        Self {
            shapes,
            meshes: HashMap::new(),
        }
    }

    /// Let pickups spin and bob, while resting items only follow the render origin and
    /// thrown weapons point where they fly.
    fn animate(
        mut commands: Commands<'_, '_>,
        time: Res<'_, Time>,
        (origin, visuals): (Res<'_, RenderOrigin>, Res<'_, ItemVisuals>),
        mut items: Query<'_, '_, ShownItem>,
    ) {
        let elapsed = time.elapsed_secs_wrapped();
        let spin = Quat::from_rotation_y(elapsed / Self::SPIN_PERIOD * TAU);
        // The lowest point of the bob still touches the floor of the pickup box.
        let phase = elapsed / Self::BOB_PERIOD * TAU;
        let bob = Self::BOB * (1. + phase.sin());
        for (id, mesh, position, resting, heading, trail, mut transform) in
            &mut items
        {
            let Some(shape) = visuals.shapes.get(&mesh.look) else {
                continue;
            };
            if let Some(heading) = heading {
                let mut first = Trail::from(position.0);
                let trail = if let Some(trail) = trail {
                    let trail = trail.into_inner();
                    trail.follow(position.0, time.delta_secs());
                    trail
                } else {
                    commands.entity(id).insert(Trail::from(position.0));
                    &mut first
                };
                let (center, turn) = trail.place(heading.0, &origin);
                transform.set_if_neq(shape.whole(center, turn));
                continue;
            }
            let place = origin.relative(position.0);
            let floor = place - Vec3::Y * ItemShape::FLOOR;
            transform.set_if_neq(match resting {
                Some(resting) => match resting.place {
                    RestingPlace::Cell => shape.whole(place, Quat::IDENTITY),
                    RestingPlace::Open => shape.resting(floor, f32::INFINITY),
                    RestingPlace::Between(width) => shape.resting(floor, width),
                },
                None => {
                    let size = shape.size * shape.scale.dropped;
                    let lift = bob * shape.edges(size).max_element();
                    Transform::from_translation(floor + Vec3::Y * lift)
                        .with_rotation(spin)
                        .with_scale(size)
                },
            });
        }
    }
}

/// Bind pickups, resting items and hand joints through the same per-layer mesh cache.
#[derive(SystemParam)]
pub(crate) struct ItemRenderer<'w, 's> {
    commands: Commands<'w, 's>,
    visuals: ResMut<'w, ItemVisuals>,
    pub(crate) meshes: ResMut<'w, Assets<Mesh>>,
    terrain: Res<'w, Terrain>,
    attached: Query<'w, 's, &'static ItemMesh>,
}

impl ItemRenderer<'_, '_> {
    /// Resample stationary items when a roof changes or a column finishes lighting.
    pub(crate) fn attach(
        mut renderer: ItemRenderer<'_, '_>,
        light: Res<'_, ClientLight>,
        items: Query<'_, '_, (Entity, ItemSource, &ItemPosition)>,
    ) {
        for (entity, (drop, resting), position) in &items {
            let id = match (drop, resting) {
                (Some(drop), _) => drop.stack.item,
                (_, Some(resting)) => resting.item,
                _ => continue,
            };
            let cell = BlockPos::from(position.0);
            // The transform already lives on the parent.
            renderer.display(entity, Some(id.into()), light.sample(cell), None);
        }
    }

    /// Replace only the layer children this renderer owns, preserving the joint or replica.
    pub(crate) fn display(
        &mut self,
        entity: Entity,
        item: Option<ItemLook>,
        level: u8,
        hand: Option<Hand>,
    ) {
        let previous = self.attached.get(entity).ok();
        let Some(look) = item else {
            // An empty hand keeps its sleeve but no stale item.
            if let Some(old) = previous {
                for child in old.layers.into_iter().flatten() {
                    self.commands.entity(child).despawn();
                }
                self.commands.entity(entity).remove::<ItemMesh>();
            }
            return;
        };
        let light = MeshTag::new(level.into());
        if let Some(old) = previous.filter(|old| old.look == look) {
            if old.level != level {
                // Only the tags change, so nothing is built or placed again.
                for child in old.layers.into_iter().flatten() {
                    self.commands.entity(child).insert(light.clone());
                }
                let relit = ItemMesh::builder()
                    .look(look)
                    .hand(old.hand)
                    .level(level)
                    .layers(old.layers);
                self.commands.entity(entity).insert(relit.build());
            }
            return;
        }
        let ItemVisuals {
            shapes,
            meshes: cache,
            ..
        } = &mut *self.visuals;
        let Some(shape) = shapes.get(&look) else {
            return;
        };
        // A joint's side and projection stay fixed for the life of its entity.
        // World items share the unmirrored right-hand geometry.
        let side = hand.map_or(Side::Right, |hand| hand.side);
        let first_person = hand.is_some_and(|hand| hand.first_person);
        let handles = cache
            .entry((look, side))
            .or_insert_with(|| shape.meshes(side, &mut self.meshes));
        let transform = hand.map_or(Transform::IDENTITY, |hand| {
            let size = shape.size * shape.scale.held;
            let height = shape.edges(size).y;
            hand.grip(shape.grip, shape.anchor, (size, height))
        });
        let mut layers = previous.map(|old| old.layers).unwrap_or_default();
        for ((layer, handle), slot) in
            RenderLayer::ALL.into_iter().zip(handles).zip(&mut layers)
        {
            if let Some(handle) = handle {
                let child = slot.get_or_insert_with(|| {
                    let mut child = self.commands.spawn(ChildOf(entity));
                    // The hand projection and its culling override belong to every mesh.
                    self.terrain.bind(&mut child, layer, first_person);
                    child.id()
                });
                // Even a reused layer can change between a palm item and a tool.
                let mesh = Mesh3d(handle.clone());
                self.commands.entity(*child).insert((
                    mesh,
                    light.clone(),
                    transform,
                ));
            } else if let Some(child) = slot.take() {
                self.commands.entity(child).despawn();
            }
        }
        let mesh = ItemMesh::builder()
            .look(look)
            .hand(hand)
            .level(level)
            .layers(layers);
        self.commands.entity(entity).insert(mesh.build());
    }

    /// Place a model in the size of its block with its middle at this point.
    pub(crate) fn afloat(
        &self,
        look: ItemLook,
        middle: Vec3,
        turn: Quat,
    ) -> Option<Transform> {
        let shape = self.visuals.shapes.get(&look)?;
        let down = turn * Vec3::Y * shape.frame.edges.y * 0.5;
        Some(
            Transform::from_translation(middle - down)
                .with_rotation(turn)
                .with_scale(Vec3::splat(shape.frame.unit)),
        )
    }
}

/// The items in the hands of the player as they are shown right now.
#[derive(SystemParam)]
pub(crate) struct HeldItems<'w, 's> {
    visuals: Option<Res<'w, ItemVisuals>>,
    joints: Query<'w, 's, &'static ItemMesh, Without<ItemPosition>>,
    places: TransformHelper<'w, 's>,
}

impl HeldItems<'_, '_> {
    /// Find where a cord leaves an item in render space, unless this hand shows another one.
    pub(crate) fn cord(&self, hand: Hand, item: ItemId) -> Option<Vec3> {
        let held = self
            .joints
            .iter()
            .find(|mesh| mesh.hand == Some(hand) && mesh.look.item == item)?;
        let shape = self.visuals.as_ref()?.shapes.get(&held.look)?;
        let layer = held.layers.into_iter().flatten().next()?;
        // Follow the real joints, so that no motion of an arm can leave the cord behind.
        let place = self.place(layer)?;
        Some(place.transform_point(shape.cord * hand.side.mirror()))
    }

    /// Place an entity by the joints of this very frame, which nothing has propagated yet.
    pub(crate) fn place(&self, entity: Entity) -> Option<GlobalTransform> {
        self.places.compute_global_transform(entity).ok()
    }
}

impl Frame {
    /// Packed positions reach 8 units from the origin of a mesh.
    const RANGE: f32 = 7.5;

    /// Measure what shows of a model.
    ///
    /// The faces of its thickened `pictures` still have transparent margins, but the rim
    /// follows the opaque texels. Both corners across the rim share a texel.
    fn new(model: &ChunkMeshes, pictures: bool) -> Self {
        let points = || {
            RenderLayer::ALL.into_iter().flat_map(move |layer| {
                let data = &model[layer];
                let faces = data.positions.as_chunks::<4>().0.iter();
                let uvs = data.uvs.as_chunks::<4>().0;
                let whole = !pictures || layer != RenderLayer::Cutout;
                faces
                    .zip(uvs)
                    .filter(move |(_, [a, .., d])| {
                        whole || Vec2::from(*a) == Vec2::from(*d)
                    })
                    .flat_map(|(corners, _)| corners.map(Vec3::from))
            })
        };
        // Whatever shows nothing counts as a whole block.
        let low = points().reduce(Vec3::min).unwrap_or(Vec3::ZERO);
        let high = points().reduce(Vec3::max).unwrap_or(Vec3::ONE);
        let edges = high - low;
        let mut frame = Self {
            base: ((low + high) * 0.5).with_y(low.y),
            edges,
            unit: edges.max_element(),
        };
        // A picture with a few visible pixels has a wide transparent margin.
        frame.fit(model);
        frame
    }

    /// Lengthen the unit until a model lies within the range of packed positions.
    fn fit(&mut self, model: &ChunkMeshes) {
        for layer in RenderLayer::ALL {
            for &corner in &model[layer].positions {
                let way = (Vec3::from(corner) - self.base).abs();
                self.unit = self.unit.max(way.max_element() / Self::RANGE);
            }
        }
    }

    /// Move a point of the cell into the units of the uploaded mesh.
    fn apply(self, point: Vec3) -> Vec3 {
        (point - self.base) / self.unit
    }
}

impl ItemShape {
    // How far the floor of the pickup box lies below its middle, in render precision.
    const FLOOR: f32 = ItemPosition::HALF as f32;

    /// Settle the size of an item and the point of its model that the hand holds.
    fn new(
        def: &ItemDef,
        model: ChunkMeshes,
        shape: Option<&BlockShape>,
        frame: Frame,
    ) -> Self {
        let grip = match (def.gear(), def.grip) {
            (Some(Gear::Bow { .. }), _) => Grip::Bow,
            (Some(Gear::Rod(_)), _) => Grip::Rod,
            (Some(Gear::Shield(_)), _) => Grip::Shield,
            (_, ItemGrip::Palm) => Grip::Palm,
            (_, ItemGrip::Handle) => Grip::Handle,
        };
        let anchor = match grip {
            // Scaling a palm item must leave its bottom in contact with the hand.
            Grip::Palm => frame.base,
            Grip::Handle | Grip::Rod => Self::shaft(shape, 3, |part| {
                // Prefer the longest vertical piece at the grip.
                part.max[1] - part.min[1]
            }),
            // The limbs lie in front of the string.
            Grip::Bow | Grip::Drawn => Self::shaft(shape, 8, |part| {
                ShapeBox::FULL.max[2] - part.min[2]
            }),
            Grip::Shield => frame.base.with_y(0.5),
        };
        let cord = Self::end(
            &model,
            if grip == Grip::Bow { Vec3::Z } else { Vec3::Y },
        );
        Self::builder()
            .model(model)
            .frame(frame)
            .grip(grip)
            .anchor(frame.apply(anchor))
            .cord(frame.apply(cord))
            .size(def.display_factors(frame.edges) * frame.unit)
            .scale(def.display.scale)
            .build()
    }

    /// Measure the model under the factors of a transform, in blocks.
    fn edges(&self, size: Vec3) -> Vec3 {
        size * self.frame.edges / self.frame.unit
    }

    /// Lay the model down on a floor, not wider than this many blocks.
    fn resting(&self, floor: Vec3, width: f32) -> Transform {
        let size = self.size * self.scale.resting;
        let fit = (width / self.edges(size).x).min(1.);
        Transform::from_translation(floor).with_scale(size * fit)
    }

    /// Show the model in the size of its block, in a cell with this middle and turn.
    fn whole(&self, center: Vec3, turn: Quat) -> Transform {
        Transform::from_translation(center + turn * (self.frame.base - 0.5))
            .with_rotation(turn)
            .with_scale(Vec3::splat(self.frame.unit))
    }

    /// Find the middle of what reaches farthest this way.
    fn end(model: &ChunkMeshes, way: Vec3) -> Vec3 {
        let points = || {
            let layers = RenderLayer::ALL.into_iter();
            let points = layers.flat_map(|layer| &model[layer].positions);
            points.copied().map(Vec3::from)
        };
        let farthest = points()
            .map(|point| point.dot(way))
            .fold(f32::MIN, f32::max);
        let (sum, count) = points()
            .filter(|point| farthest - point.dot(way) < 1e-4)
            .fold((Vec3::ZERO, 0.), |(sum, count), point| {
                (sum + point, count + 1.)
            });
        sum / f32::max(count, 1.)
    }

    /// Find the best piece at a height in sixteenths without letting the head pull an
    /// asymmetric tool off centre.
    fn shaft(
        shape: Option<&BlockShape>,
        height: u8,
        rank: impl Fn(&ShapeBox) -> u8,
    ) -> Vec3 {
        // A bare picture uses its centre line.
        let shaft = shape
            .into_iter()
            .flat_map(BlockShape::boxes)
            .filter(|part| part.min[1] <= height && height < part.max[1])
            .max_by_key(|part| rank(part));
        let (x, z) = shaft.map_or((8., 8.), |part| {
            let [x, _, z] = part.min;
            let [u, _, v] = part.max;
            (f32::from(x + u) * 0.5, f32::from(z + v) * 0.5)
        });
        Vec3::new(x, f32::from(height), z) / 16.
    }

    /// Upload one mesh per occupied layer of this shared item, which a tag lights later.
    fn meshes(
        &self,
        side: Side,
        meshes: &mut Assets<Mesh>,
    ) -> ItemLayers<Handle<Mesh>> {
        RenderLayer::ALL.map(|layer| {
            let source = &self.model[layer];
            if source.indices.is_empty() {
                return None;
            }
            let positions = source
                .positions
                .iter()
                .map(|&p| self.frame.apply(p.into()).into())
                .collect();
            // Preserve the mesher's directional shade and animation strip.
            let light = source
                .light
                .iter()
                .map(|&[_, _, shade, motion]| [0, 0, shade, motion])
                .collect();
            let mut data = ChunkMeshData::builder()
                .positions(positions)
                .uvs(source.uvs.clone())
                .colors(source.colors.clone())
                .light(light)
                .indices(source.indices.clone())
                .build();
            if side == Side::Left {
                // A reflection reverses every triangle. Restore front faces before uploading
                // so ordinary back-face culling also works for asymmetric left-hand tools.
                for [x, _, _] in &mut data.positions {
                    *x = -*x;
                }
                for triangle in data.indices.as_chunks_mut::<3>().0 {
                    triangle.swap(1, 2);
                }
            }
            Some(meshes.add(Terrain::mesh(data)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientContent, TerrainMaterial, tests::Harness};
    use voxelith_core::{BlockId, ChunkPos, ItemStack};
    use voxelith_mesh::PackedTint;

    impl Harness {
        /// Collect the expected layers one frame after spawning above the fixture's torch.
        fn spawn_drop<const N: usize>(
            &mut self,
            code: &str,
        ) -> (Entity, [Entity; N]) {
            let world = self.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let item = content.items.id(code).unwrap();
            let stack = ItemStack::fresh(item, 1, content).unwrap();
            let entity = world
                .spawn((
                    DroppedItem { stack },
                    ItemPosition(bevy::math::DVec3::new(3.5, 5.125, 5.5)),
                ))
                .id();
            self.0.update();
            let world = self.0.world();
            let layers = world.get::<Children>(entity).expect("drop layers");
            assert!(world.get::<Mesh3d>(entity).is_none(), "{code}");
            (
                entity,
                layers[..].try_into().expect("one child per nonempty layer"),
            )
        }

        /// Move a point in the cell of a model into the units of its uploaded mesh.
        pub(crate) fn mesh_point(&self, item: ItemId, point: Vec3) -> Vec3 {
            let visuals = self.0.world().resource::<ItemVisuals>();
            visuals.shapes[&item.into()].frame.apply(point)
        }

        /// Measure everything that shows of an item at its place in the world.
        fn drop_bounds(&self, entity: Entity) -> [Vec3; 2] {
            let world = self.0.world();
            let place = world.get::<Transform>(entity).unwrap();
            let layers = world.get::<Children>(entity).unwrap();
            let points = layers.iter().flat_map(|layer| {
                Terrain::unpack(self.layer_mesh(layer)).positions
            });
            let points = points.map(|p| place.transform_point(p.into()));
            let points: Vec<_> = points.collect();
            [Vec3::min, Vec3::max].map(|pick| {
                points.iter().copied().reduce(pick).expect("visible item")
            })
        }

        /// Inspect the same uploaded vertex buffers on dropped and held layers.
        pub(crate) fn layer_mesh(&self, entity: Entity) -> &Mesh {
            let world = self.0.world();
            let handle = world.get::<Mesh3d>(entity).unwrap();
            world.resource::<Assets<Mesh>>().get(handle).unwrap()
        }

        /// A body needs faces along three independent axes, unlike a flat picture.
        pub(crate) fn assert_model_faces(&self, layer: Entity) {
            let mesh = Terrain::unpack(self.layer_mesh(layer));
            let mut axes = Vec3::ZERO;
            for corners in mesh.indices.as_chunks::<3>().0 {
                let [a, b, c] =
                    corners.map(|i| Vec3::from(mesh.positions[i as usize]));
                axes = axes.max((b - a).cross(c - a).normalize().abs());
            }
            assert!(axes.abs_diff_eq(Vec3::ONE, 1e-5), "{axes:?}");
        }
    }

    /// Every model keeps its proportions. The longest edge of most things has the same
    /// length, while a tool is almost as large as its model.
    #[test]
    fn drops_match_their_shape() {
        let mut session = Harness::bundled(None);
        // The edges of the models in sixteenths of a block.
        for (code, edges, longest) in [
            ("base:raw-fish", [3., 6., 11.], 0.45),
            ("base:planks", [16., 16., 16.], 0.3),
            ("base:slab-planks", [16., 8., 16.], 0.3),
            ("base:chest", [14., 14., 14.], 0.3),
            ("base:loose-sticks", [15., 4., 15.], 0.3),
            ("base:loose-stones", [14., 4., 14.], 0.3),
            ("base:mushroom-bolete", [10., 9., 10.], 0.3),
            // The knife stays shorter than the torch and the spear.
            ("base:stone-knife", [1., 14., 3.], 0.9 * 14. / 16.),
            ("base:stone-spear", [1., 16., 3.], 0.9),
            ("base:torch", [2., 10., 2.], 0.9 * 10. / 16.),
        ] {
            let (drop, _) = session.spawn_drop::<1>(code);
            let [low, high] = session.drop_bounds(drop);
            let edges = Vec3::from(edges);
            let expected = edges / edges.max_element() * longest;
            // One step of the packed positions is far smaller.
            let size = high - low;
            assert!(size.abs_diff_eq(expected, 1e-3), "{code}: {size}");
            // It turns about its own middle.
            let middle = (low + high) / 2.;
            assert!((middle - Vec3::new(3.5, middle.y, 5.5)).length() < 1e-3);
        }
    }

    /// Nothing sinks into the ground at any moment of the bob, and everything touches it.
    #[test]
    fn drops_bob_above_the_floor() {
        use bevy::time::TimeUpdateStrategy;
        for code in ["planks", "stone-axe", "bread", "loose-sticks"] {
            let mut session = Harness::bundled(None);
            let (drop, _) = session.spawn_drop::<1>(&format!("base:{code}"));
            let step = ItemVisuals::BOB_PERIOD / 60.;
            session
                .0
                .insert_resource(TimeUpdateStrategy::ManualDuration(
                    std::time::Duration::from_secs_f32(step),
                ));
            let [low, high] = [f32::min, f32::max].map(|pick| {
                let heights = (0..60).map(|_| {
                    session.0.update();
                    session.drop_bounds(drop)[0].y
                });
                heights.reduce(pick).unwrap()
            });
            // The pickup box is centred an eighth of a block above the ground.
            assert!((0. ..2e-3).contains(&(low - 5.)), "{code}: {low}");
            assert!((0.05..0.2).contains(&(high - low)), "{code}: {high}");
        }
    }

    /// Three equal edges make a thick block of a flat picture, but it bobs no higher than
    /// any other item of its size.
    #[test]
    fn thick_pictures_bob_like_others() {
        let session = Harness::bundled(None);
        let world = session.0.world();
        let id = world.resource::<ClientContent>().0.items.id("base:flour");
        let shape =
            &world.resource::<ItemVisuals>().shapes[&id.unwrap().into()];
        let size = Vec3::splat(0.45) / shape.frame.edges * shape.frame.unit;
        assert!(size.max_element() > 1., "{size}");
        assert_eq!(shape.edges(size), Vec3::splat(0.45));
    }

    /// Whatever bakes fits between the walls of the oven, and nothing grows for it.
    #[test]
    fn baking_food_fits_the_oven() {
        let session = Harness::bundled(None);
        let world = session.0.world();
        let items = &world.resource::<ClientContent>().0.items;
        let shapes = &world.resource::<ItemVisuals>().shapes;
        for (code, open) in [("bread", 0.45), ("stone", 0.3)] {
            let id = items.id(&format!("base:{code}")).unwrap();
            let shape = &shapes[&id.into()];
            let width =
                |room| shape.edges(shape.resting(Vec3::ZERO, room).scale).x;
            assert!((width(f32::INFINITY) - open).abs() < 1e-5, "{code}");
            let expected = open.min(0.375);
            assert!((width(0.375) - expected).abs() < 1e-5, "{code}");
        }
    }

    /// A tall picture with a single visible pixel keeps its margin within the packed range,
    /// and so does a much larger model that shares its frame.
    #[test]
    fn tiny_pictures_stay_within_range() {
        let mut model = ChunkMeshes::default();
        let pixel = 1. / 32.;
        let quad = |x: f32, y: f32| {
            [[x, y, 0.5], [1., y, 0.5], [1., 2.5, 0.5], [x, 2.5, 0.5]]
        };
        // The face covers the picture, and the rim only the last pixel at its top.
        let rim = quad(1. - pixel, 2.5 - pixel);
        let face = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
        model[RenderLayer::Cutout] = ChunkMeshData::builder()
            .positions([quad(0., 0.), rim].concat())
            .uvs([face, [[0.; 2]; 4]].concat())
            .build();
        let mut frame = Frame::new(&model, true);
        assert!((frame.edges.max_element() - pixel).abs() < 1e-6);
        let fits = |frame: Frame, corners: [[f32; 3]; 4]| {
            let corners = corners.map(|corner| frame.apply(corner.into()));
            corners.iter().all(|at| at.abs().max_element() < 8.)
        };
        assert!(fits(frame, quad(0., 0.)));
        // The bent limbs of a bow can reach far beyond the bow at rest.
        let bent = quad(-4., -4.);
        assert!(!fits(frame, bent));
        model[RenderLayer::Cutout].positions = bent.to_vec();
        frame.fit(&model);
        assert!(fits(frame, bent));
    }

    /// All uploaded meshes stand on the origin and fill one unit, but a bow bends without
    /// changing its size.
    #[test]
    fn meshes_share_one_unit() {
        let session = Harness::bundled(None);
        let world = session.0.world();
        let items = &world.resource::<ClientContent>().0.items;
        let shapes = &world.resource::<ItemVisuals>().shapes;
        for (look, shape) in shapes {
            let def = items.def(look.item).unwrap();
            let float = def.gear().and_then(Gear::float);
            if float.is_some() && look.stage > 0 {
                // It has a size of its own, but stands on the origin like all others.
                let base = shape.frame.apply(shape.frame.base);
                assert_eq!(base, Vec3::ZERO, "{}", def.code);
                continue;
            }
            let rest = &shapes[&look.item.into()];
            assert_eq!(shape.size, rest.size, "{}", def.code);
            assert_eq!(shape.frame.base, rest.frame.base, "{}", def.code);
            if look.stage > 0 {
                continue;
            }
            let Frame { base, edges, .. } = shape.frame;
            assert!(shape.frame.apply(base).abs().max_element() == 0.);
            let top = shape.frame.apply(base + edges).y;
            assert!(top > 0. && top <= 1., "{}: {top}", def.code);
            let longest =
                (shape.size * edges / edges.max_element()).max_element();
            let expected = match def.grip {
                ItemGrip::Palm => match def.code.trim_start_matches("base:") {
                    "acerola" | "blueberry" | "lingonberry" | "strawberry"
                    | "egg" | "roasted-egg" => 0.26,
                    "bolete" | "roasted-bolete" | "stone" => 0.3,
                    "soybean" | "minnow" => 0.28,
                    "big-fish" => 0.8,
                    seeds if seeds.ends_with("-seeds") => 0.28,
                    "wooden-shield" => 0.85,
                    _ if def.block.is_some() => 0.3,
                    _ => 0.45,
                },
                ItemGrip::Handle => 0.9 * edges.max_element(),
            };
            let error = (longest - expected).abs();
            assert!(error < 1e-5, "{}: {longest}", def.code);
        }
    }

    /// Spears and faster arrows glide evenly along their flight in full size, arrive within
    /// a tick, and stop with the tip in the wall.
    #[test]
    fn thrown_weapons_point_where_they_fly() {
        use bevy::time::TimeUpdateStrategy;
        // A spear does more than a block in a tick, a half and a full draw less and more.
        for (code, blocks) in
            [("stone-spear", 1.1), ("arrow", 0.9), ("arrow", 1.5)]
        {
            let mut session = Harness::bundled(None);
            let half = ServerPlugin::TICK / 2;
            session
                .0
                .insert_resource(TimeUpdateStrategy::ManualDuration(half));
            let (drop, _) = session.spawn_drop::<1>(&format!("base:{code}"));
            let world = session.0.world();
            let look = world.get::<ItemMesh>(drop).unwrap().look;
            let frame = world.resource::<ItemVisuals>().shapes[&look].frame;
            // The middle of both ends of the cell, as the mesh sees them.
            let ends = [0., 1.].map(|y| frame.apply(Vec3::new(0.5, y, 0.5)));
            let start = DVec3::new(3.5, 5.125, 5.5);
            let step = DVec3::X * blocks;
            let world = session.0.world_mut();
            world.entity_mut(drop).insert(ItemHeading(Vec3::X));
            session.0.update();
            let world = session.0.world_mut();
            world.entity_mut(drop).insert(ItemPosition(start + step));
            let tips = [0, 1, 2].map(|_| {
                session.0.update();
                let shown = session.0.world().get::<Transform>(drop).unwrap();
                let [foot, tip] = ends.map(|end| shown.transform_point(end));
                // The cell of its model is as large as a block, without any spin or bob.
                let shaft = tip - foot;
                assert!(shaft.abs_diff_eq(Vec3::X, 1e-5), "{shaft}");
                tip
            });
            // The box of the item touches the wall an eighth of a block before its centre.
            let depth = ItemShape::FLOOR + Trail::DEPTH;
            // Nothing flies slower than a spear.
            let first = blocks.max(1.1) / 2.;
            for (tip, way) in tips.into_iter().zip([first, blocks, blocks]) {
                let at = (start + DVec3::X * way).as_vec3() + Vec3::X * depth;
                assert!(tip.abs_diff_eq(at, 1e-3), "{tip} instead of {at}");
            }
        }
    }

    /// Only the outer frame should be masked; the inner pane filters the scene.
    #[test]
    fn glass_drop_has_filter_and_frame() {
        let mut session = Harness::bundled(None);
        let (_, layers) = session.spawn_drop::<2>("base:glass-red");
        let world = session.0.world();
        let materials = world.resource::<Assets<TerrainMaterial>>();
        let modes = layers.map(|layer| {
            let handle =
                world.get::<MeshMaterial3d<TerrainMaterial>>(layer).unwrap();
            let mode = materials.get(handle).unwrap().base.alpha_mode;
            let vertices = Terrain::unpack(session.layer_mesh(layer)).positions;
            assert_eq!(vertices.len(), 24);
            // The mesher offsets the frame slightly beyond the pane on every face.
            let frame = vertices.iter().all(|p| {
                (Vec3::from(*p) - Vec3::Y / 2.).abs().max_element() > 0.4999
            });
            assert_eq!(
                mode,
                if frame {
                    AlphaMode::Mask(0.5)
                } else {
                    AlphaMode::Multiply
                }
            );
            mode
        });
        assert!(modes.contains(&AlphaMode::Multiply));
        assert!(modes.contains(&AlphaMode::Mask(0.5)));
    }

    /// Relight both layers of glass by their tags alone, whatever the light.
    #[test]
    fn drop_layers_follow_light() {
        let mut session = Harness::bundled(None);
        // Edit an already lit column so neither refresh can use the open-sky fallback.
        session.block(ChunkPos(IVec3::ZERO), BlockId::AIR);
        session.light(IVec2::ZERO);
        let (drop, layers) = session.spawn_drop::<2>("base:glass");
        let world = session.0.world();
        let uploads = world.resource::<Assets<Mesh>>().len();
        let tag = MeshTag::new;
        assert!(
            layers.iter().all(|&layer| {
                world.get::<MeshTag>(layer) == Some(&tag(0x0f))
            })
        );
        // An equal Transform reinserted alongside a new tag still triggers propagation.
        let ticks = |world: &World| {
            layers.map(|id| {
                let entity = world.entity(id);
                (
                    entity.get_ref::<Transform>().unwrap().last_changed(),
                    entity
                        .get_ref::<MeshMaterial3d<TerrainMaterial>>()
                        .unwrap()
                        .last_changed(),
                    entity.get_ref::<Mesh3d>().unwrap().last_changed(),
                )
            })
        };
        let stable = ticks(world);
        let torch = world
            .resource::<ClientContent>()
            .0
            .blocks
            .id("base:torch")
            .unwrap();
        let beside = |block: BlockId| {
            Harness::edit(BlockPos(IVec3::new(4, 5, 5)), block)
        };
        session.0.world_mut().write_message(beside(torch));
        session.0.update();
        let world = session.0.world();
        assert_eq!(world.get::<Children>(drop).unwrap()[..], layers);
        let shades =
            [100, 50, 80, 80, 60, 60].map(|shade| [[0, 0, shade, 0]; 4]);
        for &layer in &layers {
            assert_eq!(world.get::<MeshTag>(layer), Some(&tag(0xdf)));
            assert_eq!(
                Terrain::unpack(session.layer_mesh(layer)).light,
                shades.as_flattened()
            );
        }
        assert_eq!(ticks(world), stable, "relighting rewrote a layer");
        session.0.world_mut().write_message(beside(BlockId::AIR));
        session.0.update();
        assert_eq!(
            ticks(session.0.world()),
            stable,
            "restoring light rewrote a layer"
        );
        let world = session.0.world();
        for layer in layers {
            assert_eq!(world.get::<MeshTag>(layer), Some(&tag(0x0f)));
        }
        // No light may leave a mesh behind.
        assert_eq!(world.resource::<Assets<Mesh>>().len(), uploads);
    }

    /// Server pickup and merging both remove the replica without a final render tick.
    #[test]
    fn despawned_drop_leaves_no_layers() {
        let mut session = Harness::bundled(None);
        let (drop, layers) = session.spawn_drop::<2>("base:glass");
        let world = session.0.world_mut();
        world.despawn(drop);
        assert!(
            layers
                .into_iter()
                .all(|layer| world.get_entity(layer).is_err())
        );
    }

    /// A mirrored cactus keeps the front of its faces and the place of its spines.
    #[test]
    fn left_hand_mirrors_cards_and_faces() {
        let Harness(app, _peer) = Harness::bundled(None);
        let world = app.world();
        let blocks = &world.resource::<ClientContent>().0.blocks;
        let tables =
            world.resource::<crate::ClientAssets>().atlas.tables(blocks);
        let model = ChunkMeshes::of_block(
            blocks.id("base:cactus").unwrap(),
            &tables.blocks,
            &ColumnTints::default(),
        );
        let content = &world.resource::<ClientContent>().0;
        let def = content.items.id("base:planks").unwrap();
        let def = content.items.def(def).unwrap();
        let frame = Frame::new(&model, false);
        let shape = ItemShape::new(def, model, None, frame);
        let mut meshes = Assets::default();
        for layer in [RenderLayer::Opaque, RenderLayer::Foliage] {
            // Collect the triangles of both hands with their facing directions.
            let [right, left] = [Side::Right, Side::Left].map(|side| {
                let layers = shape.meshes(side, &mut meshes);
                let handle = layers[layer as usize].as_ref().unwrap();
                let mesh = Terrain::unpack(meshes.get(handle).unwrap());
                let triangles = mesh.indices.as_chunks::<3>().0.iter();
                let faces = triangles.map(|corners| {
                    let [a, b, c] =
                        corners.map(|i| Vec3::from(mesh.positions[i as usize]));
                    ((a + b + c) / 3., (b - a).cross(c - a))
                });
                faces.collect::<Vec<_>>()
            });
            assert_eq!(right.len(), left.len());
            let mirror = Vec3::new(-1., 1., 1.);
            for ((at, normal), (other, turned)) in right.iter().zip(&left) {
                assert!((at * mirror).abs_diff_eq(*other, 1e-3));
                assert!((normal * mirror).abs_diff_eq(*turned, 1e-4));
            }
        }
    }

    /// An icon gains a body, which turns like every other drop.
    #[test]
    fn model_free_drop_is_two_pixels_thick() {
        let mut session = Harness::new();
        let code = "base:stick";
        let (drop, [layer]) = session.spawn_drop(code);
        let world = session.0.world();
        // The fixture clock is at zero, before any pickup spin is applied.
        assert_eq!(
            world.get::<Transform>(drop).unwrap().rotation,
            Quat::IDENTITY
        );
        let items = &world.resource::<ClientContent>().0.items;
        let path = &items.def(items.id(code).unwrap()).unwrap().texture;
        let uv = world.resource::<crate::ClientAssets>().atlas.uv(path);
        let ([u, v], [s, t]) = (uv.min, uv.max);
        // Compare what the shader decodes with the CPU atlas.
        let slab = Terrain::unpack(session.layer_mesh(layer));
        // Two of 32 pixels are a sixteenth of the whole picture.
        let (h, front) = (0.5, 1. / 32.);
        assert_eq!(
            slab.positions[..4],
            [
                [-h, 0., front],
                [h, 0., front],
                [h, 1., front],
                [-h, 1., front]
            ]
        );
        let size = world.get::<Transform>(drop).unwrap().scale;
        assert_eq!(size, Vec3::splat(0.45));
        assert_eq!(slab.uvs[..4], [[u, t], [s, t], [s, v], [u, v]]);
        assert_eq!(slab.light[..8], [[0, 0, 100, 0]; 8]);
        assert_eq!(world.get::<MeshTag>(layer), Some(&MeshTag::new(0x0f)));
        assert!(slab.colors.iter().all(|&color| color == PackedTint::WHITE));
        for [_, _, z] in &slab.positions {
            assert_eq!(z.abs(), front);
        }
        // The rim closes the slab on all sides.
        session.assert_model_faces(layer);
    }

    /// Plants are as thick as icons, so none of them vanishes when it turns sideways.
    #[test]
    fn plants_have_a_body() {
        let session = Harness::bundled(None);
        let world = session.0.world();
        let content = &world.resource::<ClientContent>().0;
        let visuals = world.resource::<ItemVisuals>();
        let mut plants = 0;
        for (id, def) in content.items.iter() {
            let block = def.block.and_then(|block| content.blocks.def(block));
            let Some(block) = block.filter(|block| block.shape.is_plant())
            else {
                continue;
            };
            let model = &visuals.shapes[&id.into()].model;
            // A closed body needs no layer that shows the back of its faces.
            for layer in RenderLayer::ALL {
                let empty = model[layer].indices.is_empty();
                assert_eq!(empty, layer != RenderLayer::Cutout, "{}", def.code);
            }
            let cards = block.art.models.iter().map(|model| model.0.len());
            let faces = model[RenderLayer::Cutout].positions.as_chunks().0;
            assert!(faces.len() > 2 * cards.max().unwrap(), "{}", def.code);
            // Both faces and the whole rim of a body face away from each other.
            let areas = faces.iter().map(|corners: &[_; 4]| {
                let [a, b, _, d] = corners.map(Vec3::from_array);
                (b - a).cross(d - a)
            });
            assert!(areas.sum::<Vec3>().length() < 1e-4, "{}", def.code);
            plants += 1;
        }
        assert!(plants > 0);
    }

    /// Loose stalks are thin bodies of their own texture around the boxes of a model.
    #[test]
    fn cards_of_a_model_have_a_body() {
        let session = Harness::bundled(None);
        let world = session.0.world();
        let items = &world.resource::<ClientContent>().0.items;
        let visuals = world.resource::<ItemVisuals>();
        let atlas = &world.resource::<crate::ClientAssets>().atlas;
        let mut stalks = 0;
        let models = items.iter().flat_map(|(item, def)| {
            let looks = (0..).map(move |stage| ItemLook { item, stage });
            looks
                .zip(def.models())
                .map(move |(look, model)| (look, model, def))
        });
        for (look, model, def) in models {
            let layers = &visuals.shapes[&look].model;
            // The boxes stay on their layer, and nothing needs the backs of its faces.
            assert!(!layers[RenderLayer::Opaque].indices.is_empty());
            assert!(layers[RenderLayer::Foliage].indices.is_empty());
            let body = &layers[RenderLayer::Cutout];
            let cards = model.cards.iter().flat_map(|cards| &cards.0);
            assert_eq!(body.indices.is_empty(), model.cards.is_none());
            // Every texel comes from the sheets of the cards.
            let tiles: Vec<_> =
                cards.clone().map(|card| atlas.uv(&card.texture)).collect();
            let inside = |uv: &[f32; 2]| {
                let at = Vec2::from(*uv);
                tiles.iter().any(|tile| {
                    let [low, high] = [tile.min, tile.max].map(Vec2::from);
                    at.cmpge(low).all() && at.cmple(high).all()
                })
            };
            assert!(body.uvs.iter().all(inside), "{}", def.code);
            let faces = body.positions.as_chunks::<4>().0;
            for card in cards {
                let [a, b, _, d] = card.corners;
                let normal = (b - a).cross(d - a).normalize();
                for side in [normal, -normal] {
                    let face = card.corners.map(|corner| corner + side / 64.);
                    let drawn = faces.iter().any(|quad| {
                        face.iter().all(|corner| {
                            let mut quad = quad.iter().copied().map(Vec3::from);
                            quad.any(|at| at.abs_diff_eq(*corner, 1e-5))
                        })
                    });
                    assert!(drawn, "{} {:?}", def.code, card.corners);
                }
                stalks += 1;
            }
        }
        assert!(stalks > 0);
    }

    /// A line starts at the tip of the rod as the eye sees it, with every lens, in every view
    /// and also where a low window lifts both arms.
    #[test]
    fn lines_start_at_the_tip_of_the_rod() {
        use crate::{
            Settings, WorldCamera, avatar::AvatarSkin, cord::Cords,
            view::Perspective,
        };
        use bevy::{camera::RenderTargetInfo, ecs::system::RunSystemOnce};
        let mut session = Harness::bundled(None);
        session.equip("base:fishing-rod");
        session.0.insert_resource(AvatarSkin::default()).update();
        let content = &session.0.world().resource::<ClientContent>().0;
        let rod = content.items.id("base:fishing-rod").unwrap();
        // The middle of the upper edge of its topmost card, in the units of its mesh.
        let tip = session.mesh_point(rod, Vec3::new(7.5, 38., 2.105) / 16.);
        for (fov, height, view) in [
            (50_f32, 1080, Perspective::First),
            (70., 1080, Perspective::First),
            (110., 1080, Perspective::First),
            (110., 480, Perspective::First),
            (110., 480, Perspective::Back),
        ] {
            let world = session.0.world_mut();
            world.resource_mut::<Settings>().fov = fov;
            let mut cameras =
                world.query_filtered::<&mut Camera, With<WorldCamera>>();
            let mut camera = cameras.single_mut(world).unwrap();
            camera.computed.target_info = Some(RenderTargetInfo {
                physical_size: UVec2::new(1920, height),
                ..default()
            });
            session.0.insert_resource(view).update();
            session.0.update();
            let first_person = view == Perspective::First;
            let find = move |cords: Cords<'_, '_>,
                             held: HeldItems<'_, '_>,
                             camera: Single<
                '_,
                '_,
                &Transform,
                With<WorldCamera>,
            >| {
                let hand = Hand {
                    side: Side::Right,
                    first_person,
                };
                let shown = held.joints.iter().find(|it| it.hand == Some(hand));
                let layers = shown.unwrap().layers;
                let layer = layers.into_iter().flatten().next().unwrap();
                let tip = held.place(layer).unwrap().transform_point(tip);
                let start = cords.start(Side::Right, rod).unwrap();
                let eye = camera.compute_affine().inverse();
                [tip, start].map(|at| eye.transform_point3(at))
            };
            let world = session.0.world_mut();
            let [tip, start] = world.run_system_once(find).unwrap();
            // The shader shows hands with a lens of their own.
            let lens = if first_person { 70. } else { fov };
            let screen = |at: Vec3, lens: f32| {
                at.truncate() / -at.z / (lens.to_radians() * 0.5).tan()
            };
            let gap = screen(tip, lens).distance(screen(start, fov));
            // About a pixel of 1080.
            assert!(gap < 2e-3, "{fov} {height} {view:?}: {gap}");
        }
    }

    /// A water drop must retain the full animation strip, unlike a baked icon.
    #[test]
    fn water_drop_keeps_animation_frames() {
        let mut session = Harness::bundled(None);
        let (_, [layer]) = session.spawn_drop("base:water-fresh");
        let light = Terrain::unpack(session.layer_mesh(layer)).light;
        assert_eq!(light.len(), 24);
        assert!(light.iter().all(|v| 1 << v[3] == 32));
    }

    /// Sprite overrides apply only in the UI, and tools and food have their own geometry.
    #[test]
    fn drops_use_three_dimensional_models() {
        let mut session = Harness::bundled(None);
        for code in [
            "base:torch",
            "base:torch-out",
            "base:fire-pit",
            "base:stone-axe",
            "base:stick",
            "base:bolete",
        ] {
            let (_, [layer]) = session.spawn_drop(code);
            session.assert_model_faces(layer);
        }
    }

    /// Planks keep the original six full tiles when standalone artwork is packed.
    #[test]
    fn planks_keep_model_faces() {
        let session = Harness::bundled(None);
        let world = session.0.world();
        let content = &world.resource::<ClientContent>().0;
        let visuals = world.resource::<ItemVisuals>();
        let layout = &world.resource::<crate::ClientAssets>().atlas;
        let planks = content.items.id("base:planks").unwrap();
        let def = content.items.def(planks).unwrap();
        let face = layout.uv(&def.texture);
        // Every model face must still use the complete, untinted planks tile.
        let planks_mesh =
            &visuals.shapes[&planks.into()].model[RenderLayer::Opaque];
        let ([u, v], [s, t]) = (face.min, face.max);
        assert_eq!(planks_mesh.indices.len(), 6 * 6);
        assert_eq!(planks_mesh.uvs, [[u, t], [s, t], [s, v], [u, v]].repeat(6));
        assert_eq!(planks_mesh.colors, [PackedTint::WHITE; 24]);
    }

    /// A bow bends step by step, and only a full draw shows its last model.
    #[test]
    fn power_picks_the_drawn_model() {
        let item = ItemId(3);
        for (models, power, stage) in [
            (3, 0., 1),
            (3, 0.01, 1),
            (3, 0.49, 1),
            (3, 0.51, 2),
            (3, 0.99, 2),
            (3, 1., 3),
            (1, 0.5, 1),
            (0, 1., 0),
        ] {
            let look = ItemLook::drawn(item, models, power);
            assert_eq!(look, ItemLook { item, stage }, "{models} {power}");
        }
        assert_eq!(ItemLook::from(item).stage, 0);
        // The arms of a body never hold more than the first bend.
        for (power, stage) in [(0., 1), (1., 1)] {
            let look = ItemLook::drawn(item, 4, power).at_arms_length();
            assert_eq!(look, ItemLook { item, stage });
        }
        assert_eq!(ItemLook::from(item).at_arms_length().stage, 0);
    }
}
