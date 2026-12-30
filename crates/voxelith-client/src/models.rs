//! Keep a model in every cell that changes without another mesh of its chunk.
use bevy::{
    ecs::system::{StaticSystemParam, SystemParam},
    platform::collections::HashSet,
    prelude::*,
};
use voxelith_core::{BlockPos, RenderLayer};

use crate::{
    blanks::Framed,
    chunks::Notes,
    render::{RenderOrigin, Terrain},
};

/// Looks at one kind of thing in single cells of the loaded world, and draws it.
///
/// This belongs to the parameters of a system, which have everything that a mesh takes.
pub(crate) trait CellMesher: SystemParam + 'static {
    /// What the server tells about such a cell.
    type Note: PartialEq + Send + Sync + 'static;
    /// Everything that decides how the cell looks. The same look never needs another mesh.
    type Look: Copy + PartialEq + Send + Sync + 'static;

    /// How wide the lines of the frames are in pixels from close by, if it has any.
    const FRAMED: Option<f32> = None;

    /// Look at one cell, which can have nothing to show in spite of the note.
    fn look(
        this: &Self::Item<'_, '_>,
        pos: BlockPos,
        note: &Self::Note,
    ) -> Option<Self::Look>;

    /// Upload the mesh, which is the default one if there is nothing solid.
    fn draw(this: &mut Self::Item<'_, '_>, look: &Self::Look) -> Handle<Mesh>;

    /// Upload the frames, unless those for the last look will do.
    fn frame(
        _this: &mut Self::Item<'_, '_>,
        _look: &Self::Look,
        _last: Option<&Self::Look>,
    ) -> Option<Handle<GizmoAsset>> {
        None
    }
}

/// The model in one cell together with the state that it shows.
#[derive(Component)]
pub(crate) struct CellModel<M: CellMesher> {
    pub(crate) pos: BlockPos,
    shown: M::Look,
}

impl<M: CellMesher> CellModel<M> {
    /// Keep one model in every noted cell, and rebuild it only for a visible change.
    ///
    /// Light and heat change without any news, so each model looks at its own cell in every
    /// frame. New ones can only come with a new note.
    pub(crate) fn sync(
        mut commands: Commands<'_, '_>,
        notes: Res<'_, Notes<M::Note>>,
        (origin, terrain): (Res<'_, RenderOrigin>, Res<'_, Terrain>),
        mesher: StaticSystemParam<'_, '_, M>,
        mut models: Query<
            '_,
            '_,
            (Entity, &mut Self, &mut Mesh3d, Option<&mut Gizmo>),
        >,
        mut missing: Local<'_, HashSet<BlockPos>>,
    ) {
        let mut mesher = mesher.into_inner();
        if notes.is_changed() {
            missing.extend(notes.iter().map(|(pos, _)| pos));
        }
        for (entity, mut model, mut mesh, frames) in &mut models {
            let pos = model.pos;
            let note = notes.get(pos);
            let look = note.and_then(|note| M::look(&mesher, pos, note));
            let Some(next) = look else {
                commands.entity(entity).despawn();
                continue;
            };
            missing.remove(&pos);
            if model.shown == next {
                continue;
            }
            let last = std::mem::replace(&mut model.shown, next);
            mesh.0 = M::draw(&mut mesher, &next);
            if let Some(mut frames) = frames
                && let Some(handle) = M::frame(&mut mesher, &next, Some(&last))
            {
                frames.handle = handle;
            }
        }
        for pos in missing.drain() {
            let note = notes.get(pos);
            let look = note.and_then(|note| M::look(&mesher, pos, note));
            let Some(shown) = look else { continue };
            let mesh = Mesh3d(M::draw(&mut mesher, &shown));
            let layer = RenderLayer::Opaque;
            let model = terrain.spawn(&mut commands, &origin, pos, layer, mesh);
            let mut model = commands.entity(model);
            model.insert(Self { pos, shown });
            if let Some(width) = M::FRAMED {
                let handle = M::frame(&mut mesher, &shown, None);
                let frames = Gizmo {
                    handle: handle.unwrap_or_default(),
                    // Many lines share a plane with the voxels or with what is below them.
                    depth_bias: -0.001,
                    ..default()
                };
                model.insert((frames, Framed(width)));
            }
        }
    }
}
