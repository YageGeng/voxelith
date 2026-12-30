//! The body of an animal: the parts of its model, and the clip that bends them.
use std::sync::Arc;
use voxelith_light::PackedLight;

use bevy::{
    camera::visibility::NoFrustumCulling, mesh::MeshTag, prelude::*,
    render::batching::NoAutomaticBatching,
};
use voxelith_protocol::AnimalLook;

use super::{
    Species,
    model::{AnimalModel, Clip},
};

/// One part of a figure, marked so that joints of travellers never match its queries.
#[derive(Component)]
pub(crate) struct AnimalPart;

/// The joints of a figure, borrowed by everything that shows an animal.
pub(crate) type Joints<'w, 's> = Query<
    'w,
    's,
    (&'static mut Transform, &'static mut MeshTag),
    With<AnimalPart>,
>;

/// The body of one animal, wherever it is attached.
pub(super) struct Figure {
    pub(super) look: AnimalLook,
    /// Kept at hand, because every frame needs it.
    pub(super) species: Arc<Species>,
    /// The places of its parts in the model and their entities.
    pub(super) parts: Vec<(usize, Entity)>,
}

impl Figure {
    /// Assemble the parts that this animal has below a root.
    pub(super) fn spawn(
        commands: &mut Commands<'_, '_>,
        species: &Arc<Species>,
        root: Entity,
        look: &AnimalLook,
        in_arms: bool,
    ) -> Self {
        let [grown, young] = &species.hides;
        let [world, arms] = if look.grown { grown } else { young };
        let hide = if in_arms { arms } else { world };
        let mut entities: Vec<Option<Entity>> = Vec::new();
        let worn = species.model.worn(look);
        let parts = species.model.skeleton.parts.iter().zip(&species.meshes);
        for ((part, mesh), worn) in parts.zip(worn) {
            let parent =
                part.parent.and_then(|i| entities.get(i).copied().flatten());
            entities.push(worn.then(|| {
                let mut entity = commands.spawn((
                    AnimalPart,
                    ChildOf(parent.unwrap_or(root)),
                    Transform::default(),
                    Mesh3d(mesh.clone()),
                    MeshTag::default(),
                    MeshMaterial3d(hide.clone()),
                ));
                if in_arms {
                    // The projection of the hands moves it away from its bounds.
                    entity.insert((NoFrustumCulling, NoAutomaticBatching));
                }
                entity.id()
            }));
        }
        let parts = entities.into_iter().enumerate();
        Self {
            look: look.clone(),
            species: Arc::clone(species),
            parts: parts.filter_map(|(i, id)| Some((i, id?))).collect(),
        }
    }

    /// Find the joint between the neck and the head, which every model has.
    pub(super) fn neck(&self) -> Option<Entity> {
        let head = self.species.model.head;
        let (_, entity) = self.parts.iter().find(|(i, _)| *i == head)?;
        Some(*entity)
    }

    /// Take the figure apart, but keep what it was attached to.
    pub(super) fn despawn(&self, commands: &mut Commands<'_, '_>) {
        for (_, entity) in &self.parts {
            // A part may already be gone along with its parent.
            commands.entity(*entity).try_despawn();
        }
    }

    /// Bend all joints and light them alike, touching only what changes. Tell whether all of
    /// them were there.
    pub(super) fn show(
        &self,
        playback: &Playback,
        share: f32,
        level: PackedLight,
        joints: &mut Joints<'_, '_>,
    ) -> bool {
        let light = MeshTag::new(level.into());
        let mut complete = true;
        for &(index, entity) in &self.parts {
            // The parts of a fresh figure arrive with the next frame.
            let Ok((mut joint, mut tag)) = joints.get_mut(entity) else {
                complete = false;
                continue;
            };
            let pose = self.species.model.pose(
                index,
                playback.clip,
                playback.phase,
                self.look.grown,
            );
            let pose = if share < 1. {
                Transform {
                    translation: joint
                        .translation
                        .lerp(pose.translation, share),
                    rotation: joint.rotation.slerp(pose.rotation, share),
                    scale: pose.scale,
                }
            } else {
                pose
            };
            joint.set_if_neq(pose);
            tag.set_if_neq(light.clone());
        }
        complete
    }
}

/// A clip on its way, and the rest of the blend from the one before.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Playback {
    pub(super) clip: Clip,
    pub(super) phase: f32,
    pub(super) blend: f32,
}

impl Playback {
    /// Joints glide into a new clip for this long.
    const BLEND_SECONDS: f32 = 0.15;

    /// Go on by some time and way. Returns how much of the pose to take over right now.
    pub(super) fn advance(
        &mut self,
        model: &AnimalModel,
        clip: Clip,
        seconds: f32,
        blocks: f32,
    ) -> f32 {
        if clip != self.clip {
            // A cycle of steps goes on between walk and run, so no foot starts anew.
            if !matches!(
                (self.clip, clip),
                (Clip::Walk, Clip::Run) | (Clip::Run, Clip::Walk)
            ) {
                self.phase = 0.;
            }
            self.clip = clip;
            self.blend = Self::BLEND_SECONDS;
        }
        self.phase = model.advance(clip, self.phase, seconds, blocks);
        let share = if self.blend > seconds {
            seconds / self.blend
        } else {
            1.
        };
        self.blend = (self.blend - seconds).max(0.);
        share
    }
}
