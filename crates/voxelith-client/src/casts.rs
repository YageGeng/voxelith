//! Mirror the metal in the moulds of the loaded world, and draw it as high as it stands.
use std::ops::DerefMut;

use bevy::{ecs::system::SystemParam, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, Cast, Casting, Content, Face, ItemId, ShapeBox,
    VoxelFace, VoxelLayer,
};
use voxelith_light::PackedLight;
use voxelith_mesh::{ChunkMeshData, PackedTint, UvRect};
use voxelith_protocol::CastChanged;

use crate::{
    ClientAssets, ClientContent, ClientLight, ClientSet, ClientState,
    chunks::{Notes, TerrainQuery},
    climate::ClientClock,
    items::Glow,
    models::{CellMesher, CellModel},
    render::Terrain,
};

pub(crate) struct CastPlugin;

impl Plugin for CastPlugin {
    /// Draw after lighting and after the origin has settled for this frame.
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            CellModel::<CastMesher<'static>>::sync
                .after(ClientSet::Present)
                .run_if(in_state(ClientState::Playing)),
        );
    }
}

/// Every mould in the loaded chunks that is not new and empty.
pub(crate) type Casts = Notes<Cast>;

impl Notes<Cast> {
    /// Read what is in a mould of this kind. The new ones have no note.
    pub(crate) fn at(&self, pos: BlockPos, casting: &Casting) -> Cast {
        self.get(pos).copied().unwrap_or_else(|| casting.fresh())
    }

    /// Take over what is in a mould now, if there is one.
    pub(crate) fn update(
        this: &mut impl DerefMut<Target = Self>,
        CastChanged { pos, cast }: CastChanged,
        block: Option<BlockId>,
        content: &Content,
    ) {
        match block.and_then(|block| content.castings.get(block)) {
            Some(casting) if cast == casting.fresh() => {
                Self::forget(this, pos);
            },
            Some(_) => Self::set(this, pos, cast),
            None => tracing::debug!("ignored {cast:?} at {pos:?}"),
        }
    }
}

/// Everything that decides how a mould looks beyond its block.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
struct Look {
    mould: BlockId,
    #[builder(default)]
    metal: Option<ItemId>,
    units: u16,
    glow: Glow,
    /// It is about to break.
    cracked: bool,
    light: PackedLight,
}

/// Draw the metal in the hollow of its mould, and the cracks around it.
#[derive(SystemParam)]
struct CastMesher<'w> {
    content: Res<'w, ClientContent>,
    clock: Res<'w, ClientClock>,
    light: Res<'w, ClientLight>,
    terrain: TerrainQuery<'w>,
    assets: Res<'w, ClientAssets>,
    meshes: ResMut<'w, Assets<Mesh>>,
}

impl CastMesher<'_> {
    /// How far the metal stays away from the walls, which share its planes.
    const GAP: f32 = 0.002;

    /// So few uses are left when a mould shows cracks.
    const CRACKED: u16 = 2;

    /// Look up the six pictures of a block.
    fn picture(&self, block: BlockId) -> Option<[UvRect; 6]> {
        let def = self.content.0.blocks.def(block)?;
        let textures = def.art.textures.each_ref();
        Some(textures.map(|it| self.assets.atlas.uv(it.path())))
    }

    /// Look for the picture of a cold metal. The pack has one as soon as anything solid is
    /// cast from it.
    fn metal_picture(&self, metal: ItemId) -> Option<[UvRect; 6]> {
        let content = &self.content.0;
        let mut castings = content.castings.all().iter();
        let solid = castings
            .find_map(|it| content.items.def(it.output(metal)?)?.block)?;
        self.picture(solid)
    }

    /// Build the metal up to its present height, and what the mould shows of its age.
    fn build(&self, look: &Look) -> Option<ChunkMeshData> {
        let content = &self.content.0;
        let casting = content.castings.get(look.mould)?;
        let own = self.picture(look.mould)?;
        let mut data = ChunkMeshData::default();
        if look.units > 0 {
            let share = f32::from(look.units) / f32::from(casting.units);
            let (color, uvs) =
                look.glow.shade(self.assets.atlas.white(), || {
                    let metal = look.metal;
                    metal.and_then(|it| self.metal_picture(it)).unwrap_or(own)
                });
            data = Self::metal(&casting.hollow, share, |sides| {
                let tint = PackedTint::from(color.to_array());
                let sides = sides.into_iter().map(|side| (side, tint));
                let level = look.glow.level(look.light);
                ChunkMeshData::of_faces(sides, &uvs, level)
            });
        }
        if look.cracked {
            let sides = Self::cracks(content, look.mould).into_iter();
            let sides = sides.map(|side| (side, PackedTint::from([0.3; 3])));
            let mut cracks = ChunkMeshData::of_faces(sides, &own, look.light);
            for place in &mut cracks.positions {
                let [_, y, _] = place;
                *y += Self::GAP;
            }
            let first = data.positions.len() as u32;
            data.positions.append(&mut cracks.positions);
            data.uvs.append(&mut cracks.uvs);
            data.colors.append(&mut cracks.colors);
            data.light.append(&mut cracks.light);
            data.indices
                .extend(cracks.indices.iter().map(|it| it + first));
        }
        Some(data).filter(|data| !data.positions.is_empty())
    }

    /// Fill the hollow from the ground up, and lower the surface to where the metal ends.
    #[expect(clippy::cast_sign_loss, reason = "a share is never negative")]
    fn metal(
        hollow: &[VoxelLayer],
        share: f32,
        draw: impl FnOnce(Vec<VoxelFace>) -> ChunkMeshData,
    ) -> ChunkMeshData {
        let floor = hollow.iter().take_while(|it| it.is_empty()).count();
        let depth = hollow.len() - floor;
        let surface = floor as f32 + share.clamp(0., 1.) * depth as f32;
        let filled = (surface.ceil() as usize).min(hollow.len());
        let layers = hollow.get(..filled).unwrap_or_default();
        let mut data = draw(VoxelLayer::faces(layers));
        for place in &mut data.positions {
            let [_, y, _] = place;
            *y = y.min(surface / 16.) - Self::GAP;
        }
        data
    }

    /// Run two broken lines over the top of a mould.
    fn cracks(content: &Content, mould: BlockId) -> Vec<VoxelFace> {
        /// The voxels of both lines, by X and Z.
        const LINES: [(u8, u8); 14] = [
            (3, 4),
            (4, 4),
            (4, 5),
            (5, 6),
            (5, 7),
            (6, 7),
            (6, 8),
            (12, 11),
            (11, 11),
            (11, 10),
            (10, 9),
            (10, 8),
            (9, 8),
            (9, 7),
        ];
        let def = content.blocks.def(mould);
        let boxes = def.into_iter().flat_map(|def| def.shape.collision_boxes());
        let boxes: Vec<&ShapeBox> = boxes.collect();
        let top = boxes.iter().map(|part| part.max[1]).max();
        let top = top.unwrap_or_default();
        let whole = |x: u8, z: u8| {
            boxes.iter().any(|part| {
                part.max[1] == top
                    && (part.min[0]..part.max[0]).contains(&x)
                    && (part.min[2]..part.max[2]).contains(&z)
            })
        };
        let lines = LINES.into_iter().filter(|&(x, z)| whole(x, z));
        lines
            .filter_map(|(x, z)| {
                let bounds = ShapeBox::from([x, top.checked_sub(1)?, z]);
                let face = Face::Up;
                Some(VoxelFace { face, bounds })
            })
            .collect()
    }
}

impl CellMesher for CastMesher<'static> {
    type Note = Cast;
    type Look = Look;

    /// Look into one mould. An empty one with a few marks looks like a new one, which has
    /// nothing to show.
    fn look(this: &CastMesher<'_>, pos: BlockPos, cast: &Cast) -> Option<Look> {
        let mould = this.terrain.target(pos)?;
        let uses = this.content.0.castings.get(mould)?.uses;
        let cracked = cast.uses <= CastMesher::CRACKED && cast.uses < uses;
        if cast.melt.is_none() && !cracked {
            return None;
        }
        let hours = this.clock.now().total_hours;
        Some(
            Look::builder()
                .mould(mould)
                .metal(cast.melt.map(|melt| melt.metal))
                .units(cast.melt.map_or(0, |melt| melt.units))
                .glow(Glow::new(cast.degrees(hours)))
                .cracked(cracked)
                .light(this.light.sample(pos))
                .build(),
        )
    }

    /// Upload the metal and the cracks.
    fn draw(this: &mut CastMesher<'_>, look: &Look) -> Handle<Mesh> {
        let data = this.build(look);
        data.map(|data| this.meshes.add(Terrain::mesh(data)))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use voxelith_core::ColumnPos;

    use super::*;
    use crate::tests::Harness;
    use voxelith_core::{ChunkPos, ChunkStorage, Hot, LocalIndex, Melt};
    use voxelith_protocol::{ChunkData, ColumnUnload, TerrainEvent};

    const CHUNK: ChunkPos = ChunkPos(IVec3::ZERO);

    impl Harness {
        /// Stream a layer of air with one mould and tell what is in it.
        fn foundry(cast: impl Fn(&Casting) -> Option<Cast>) -> (Self, Cast) {
            let mut session = Self::bundled(None);
            let world = session.0.world_mut();
            let content = Arc::clone(&world.resource::<ClientContent>().0);
            let mould = content.blocks.id("base:mould-hammer").unwrap();
            let casting = content.castings.get(mould).unwrap();
            let mut cells = ChunkStorage::Uniform(BlockId::AIR);
            cells.set(LocalIndex(5), mould);
            let known = cast(casting).map(|cast| {
                (LocalIndex(5), voxelith_core::CellNote::Cast(cast))
            });
            world.write_message(TerrainEvent::Data(
                ChunkData::builder()
                    .pos(CHUNK)
                    .cells(cells.into())
                    .notes(known.into_iter().collect())
                    .build(),
            ));
            session.0.update();
            (session, casting.fresh())
        }
    }

    /// The surface rises with the units and never leaves the hollow.
    #[test]
    fn metal_rises_in_its_hollow() {
        let content = crate::tests::Harness::bundled(None);
        let content = &content.0.world().resource::<ClientContent>().0;
        let mould = content.blocks.id("base:mould-hammer").unwrap();
        let hollow = &content.castings.get(mould).unwrap().hollow;
        let uvs = [voxelith_mesh::UvRect {
            min: [0.; 2],
            max: [1.; 2],
        }; 6];
        let top = |share| {
            let data = CastMesher::metal(hollow, share, |sides| {
                let sides = sides.into_iter();
                let sides = sides.map(|side| (side, PackedTint::WHITE));
                ChunkMeshData::of_faces(sides, &uvs, PackedLight::default())
            });
            let heights = data.positions.iter().map(|[_, y, _]| *y);
            heights.fold(0., f32::max) + CastMesher::GAP
        };
        let depth = (hollow.len() - 1) as f32;
        for share in [0.05, 0.5, 0.75, 1.] {
            let expected = (1. + share * depth) / 16.;
            assert!((top(share) - expected).abs() < 1e-5, "{share}");
        }
    }

    /// The notes follow the server, and a mould that is as good as new needs none.
    #[test]
    fn moulds_follow_the_server() {
        let pos = CHUNK.block(LocalIndex(5));
        let (mut session, fresh) = Harness::foundry(|casting| {
            let metal = casting.outputs[0].0;
            Some(Cast {
                melt: Some(Melt { metal, units: 40 }),
                hot: Some(Hot::new(1200, 0.)),
                ..casting.fresh()
            })
        });
        let known = |session: &Harness| {
            session.0.world().resource::<Casts>().get(pos).copied()
        };
        let full = known(&session).expect("some metal");
        let send = |session: &mut Harness, event| {
            session.0.world_mut().write_message(event);
            session.0.update();
            session.0.world().resource::<Casts>().get(pos).copied()
        };
        let cast = Cast { uses: 1, ..fresh };
        let change = |cast| TerrainEvent::Cast(CastChanged { pos, cast });
        assert_eq!(send(&mut session, change(cast)), Some(cast));
        assert_eq!(send(&mut session, change(fresh)), None);
        assert_eq!(send(&mut session, change(full)), Some(full));
        // Metal and cracks have a model, and a few marks have none.
        let mut models = |uses, melt| {
            let hot = fresh.hot;
            let cast = Cast { uses, melt, hot };
            let world = session.0.world_mut();
            world.write_message(TerrainEvent::Cast(CastChanged { pos, cast }));
            session.0.update();
            session.0.update();
            let world = session.0.world_mut();
            world
                .query::<&CellModel<CastMesher<'static>>>()
                .iter(world)
                .count()
        };
        let most = fresh.uses;
        assert_eq!(models(most - 1, None), 0);
        assert_eq!(models(most - 1, full.melt), 1);
        assert_eq!(models(most - 1, None), 0);
        assert_eq!(models(CastMesher::CRACKED, None), 1);
        assert_eq!(send(&mut session, change(full)), Some(full));
        // Another block takes no metal, and late news about one change nothing.
        assert_eq!(send(&mut session, Harness::edit(pos, BlockId::AIR)), None);
        assert_eq!(send(&mut session, change(full)), None);
        let unload = TerrainEvent::Unload(ColumnUnload(ColumnPos::default()));
        assert_eq!(send(&mut session, unload), None);
        assert_eq!(send(&mut session, change(full)), None);
    }
}
