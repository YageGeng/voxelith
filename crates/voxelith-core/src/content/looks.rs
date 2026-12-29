//! Expand a block file that turns or joins its neighbours into one block per look.
use std::sync::Arc;

use typed_builder::TypedBuilder;

use super::{BlockDef, BlockModel, ItemModel, TextureRef, blocks::BlockLinks};
use crate::{BlockShape, Facing};

/// A resolved block file and whatever its other looks are made of.
#[derive(TypedBuilder)]
pub(super) struct Looks<'a> {
    pub(super) def: BlockDef,
    pub(super) links: BlockLinks<'a>,
    /// What the block reaches out with to a neighbour in the north.
    #[builder(default)]
    pub(super) arms: Option<ItemModel>,
    /// What closes the block in the north as long as nobody is there.
    #[builder(default)]
    pub(super) ends: Option<ItemModel>,
}

impl<'a> Looks<'a> {
    /// List all blocks of the file. The first one keeps its code and its item.
    ///
    /// Joining blocks follow in the order of a mask with one bit per [`Facing`].
    pub(super) fn expand(self) -> Vec<(BlockDef, BlockLinks<'a>)> {
        let joins = self.arms.is_some() || self.ends.is_some();
        let forms: Vec<(String, Vec<Facing>)> = if joins {
            (0..1 << Facing::ALL.len())
                .map(|mask| {
                    let sides = Facing::ALL
                        .into_iter()
                        .filter(|&side| mask & (1 << side as u8) != 0);
                    let mut suffix = String::new();
                    for side in sides.clone() {
                        suffix.push_str(if suffix.is_empty() {
                            "-"
                        } else {
                            ""
                        });
                        suffix.extend(side.name().chars().next());
                    }
                    (suffix, sides.collect())
                })
                .collect()
        } else if self.def.facing().is_some() {
            let suffix = |side: Facing| match side {
                Facing::North => String::new(),
                _ => format!("-{}", side.name()),
            };
            Facing::ALL.map(|side| (suffix(side), vec![side])).into()
        } else {
            return vec![(self.def, self.links)];
        };
        let code = &self.def.code;
        let codes: Arc<[String]> = forms
            .iter()
            .map(|(suffix, _)| format!("{code}{suffix}"))
            .collect();
        forms
            .into_iter()
            .map(|(suffix, sides)| {
                let mut links = self.links.clone();
                links.looks = Arc::clone(&codes);
                let def = self.look(&suffix, &sides);
                links.suffix = suffix;
                (def, links)
            })
            .collect()
    }

    /// Build one look: turned to its only side, or with an arm to each of them and an end
    /// at all others.
    fn look(&self, suffix: &str, sides: &[Facing]) -> BlockDef {
        let mut def = self.def.clone();
        let art = &self.def.art;
        let mut pieces: Vec<(&BlockShape, &[Option<TextureRef>], Facing)> =
            Vec::with_capacity(1 + Facing::ALL.len());
        if self.arms.is_some() || self.ends.is_some() {
            pieces.push((&self.def.shape, &art.part_textures, Facing::North));
            pieces.extend(Facing::ALL.into_iter().filter_map(|side| {
                let joined = sides.contains(&side);
                let piece = if joined { &self.arms } else { &self.ends };
                let piece = piece.as_ref()?;
                Some((&piece.shape, &piece.part_textures[..], side))
            }));
        } else if let &[facing] = sides {
            pieces.push((&self.def.shape, &art.part_textures, facing));
            def.state_mut().facing = Some(facing);
            def.art.textures = facing.turned(&art.textures);
            if let Some(tint) = &mut def.art.tint {
                tint.faces = facing.turned(&tint.faces);
            }
            def.art.models =
                art.models.iter().map(|m| m.turned(facing)).collect();
        }
        def.art.part_textures = pieces
            .iter()
            .flat_map(|(_, textures, _)| textures.iter().cloned())
            .collect();
        def.art.part_facings = pieces
            .iter()
            .flat_map(|(_, textures, side)| textures.iter().map(|_| *side))
            .collect();
        let shapes: Vec<_> = pieces
            .iter()
            .map(|&(shape, _, side)| (shape, side))
            .collect();
        def.shape = BlockShape::assembled(&shapes);
        if !suffix.is_empty() {
            let state = def.state_mut();
            state.look_of = Some(self.def.code.clone());
            def.code.push_str(suffix);
            def.no_item = true;
        }
        def
    }
}

impl BlockModel {
    /// Turn all cards about the middle of the block, from north to `facing`.
    fn turned(&self, facing: Facing) -> Self {
        let mut model = self.clone();
        for corner in model.0.iter_mut().flat_map(|card| &mut card.corners) {
            for _ in 0..facing as u8 {
                (corner.x, corner.z) = (1. - corner.z, corner.x);
            }
        }
        model
    }
}
