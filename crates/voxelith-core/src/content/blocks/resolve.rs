//! Resolve the pictures, models and traits of one block file, as far as they need no IDs.
use std::sync::Arc;

use super::{Block, BlockLinks, FaceSelector, OverlayFile, SupportFile, Tint};
use crate::{
    BlockArt, BlockDef, BlockMining, BlockModel, BlockPlant, BlockShape,
    BlockTint, ContentError, ItemModel, Particles, Pattern, RenderLayer,
    VoxelLayer, WindMode, Work,
    content::{
        BlockOverlay, card::ModelLimits, colormap::Colormaps, looks::Looks,
        model::ModelFile, pack::PackFile, patterns::PatternLinks,
    },
    shape::{ModelKind, ShapeFile},
};

/// Resolve one definition against its pack, the maps of all packs and their patterns.
pub(super) struct BlockFile<'a, 'b> {
    pub(super) file: PackFile<'a>,
    pub(super) colormaps: &'b Colormaps,
    pub(super) patterns: &'b [PatternLinks<'a>],
}

impl<'a> BlockFile<'a, '_> {
    /// Compile everything that does not need the IDs of other blocks or items.
    pub(super) fn resolve(
        self,
        mut block: Block,
    ) -> Result<Looks<'a>, ContentError> {
        let code = self.file.code(&block.code);
        block.check(&code, &self.file)?;
        self.file.check_name("code", &block.code)?;
        let work = block.craft.as_ref().and_then(|craft| craft.work);
        let mut shape = if work == Some(Work::Knapping) {
            Pattern::PLATE.into()
        } else {
            block.shape.take().unwrap_or_default()
        };
        if let Some(name) = &shape.pattern {
            let form = PatternLinks::form(self.patterns, &self.file, name)?;
            shape.shape.mold(VoxelLayer::faces(&form));
        }
        let full = shape.shape.is_full();
        // Keep fluid rendering independent of collision and light opacity.
        let render = if block.fluid {
            RenderLayer::Fluid
        } else if shape.shape.is_plant() || (full && !block.models.is_empty()) {
            // A full block with models consists of leaves instead of faces.
            RenderLayer::Foliage
        } else {
            block.render
        };
        // Only omitted attenuation follows the shape and layer defaults.
        let light_opacity = match block.light_opacity {
            Some(level) => level.0,
            None if full && render == RenderLayer::Opaque => BlockDef::OPAQUE,
            None => 0,
        };
        let state = block.state.as_mut();
        let sides = state.map(|state| (state.arms.take(), state.ends.take()));
        let (arms, ends) = sides.unwrap_or_default();
        let side = |side: Option<ShapeFile>, kind| {
            side.map(|it| self.faces(it, kind, &block)).transpose()
        };
        let arms = side(arms, ModelKind::Arms)?;
        let ends = side(ends, ModelKind::Ends)?;
        let plant = self.plant(&block)?;
        let (shape, art) = self.art(&mut block, shape, render)?;
        let mining = BlockMining::builder()
            .hardness(block.hardness)
            .tool(block.tool)
            .tier(block.tier);
        let support = match &block.support {
            Some(SupportFile::Side(side)) => Some((*side).into()),
            // Codes in a list wait for the IDs of all blocks.
            _ => None,
        };
        let def = BlockDef::builder()
            .code(code)
            .solid(block.solid)
            .shape(shape)
            .replaceable(block.replaceable)
            .support(support)
            .light_opacity(light_opacity)
            .light_emission(block.light_emission.0)
            .fluid(block.fluid)
            .water(block.water)
            .buries(block.buries)
            .porous(block.porous)
            .climbable(block.climbable)
            .ore_trace(block.ore_trace)
            .insulation(block.insulation)
            .pace(block.pace.unwrap_or(1.))
            .cellar_wall(block.cellar_wall)
            .ground(block.ground)
            .no_item(block.no_item)
            .grip(block.grip)
            .mining(mining.build())
            .art(art)
            .plant(plant)
            .container(block.container.as_ref().map(Into::into))
            .state(block.state.as_ref().map(Into::into))
            .craft(block.craft.as_ref().map(Into::into))
            .build();
        let links = BlockLinks::builder()
            .file(self.file)
            .block(Arc::new(block))
            .build();
        Ok(Looks::builder()
            .def(def)
            .links(links)
            .arms(arms)
            .ends(ends)
            .build())
    }

    /// Resolve all pictures and models, together with the shape that they cover.
    fn art(
        &self,
        block: &mut Block,
        shape: ShapeFile,
        render: RenderLayer,
    ) -> Result<(BlockShape, BlockArt), ContentError> {
        // Resolve semantic references before looking for face PNGs.
        let tint = block.tint.take().map(|tint| self.tint(tint)).transpose()?;
        // Share face fallback, strip validation and box overrides with item models.
        let ItemModel {
            shape,
            textures,
            part_textures,
            ..
        } = self.faces(shape, ModelKind::Block, block)?;
        let usual = WindMode::usual(&shape, render, block.water, block.hangs());
        let wind = block.wind.unwrap_or(usual);
        if !usual.allows(wind) {
            let reason =
                "expected none or a mode that suits this kind of block";
            return Err(self.file.invalid("wind", reason));
        }
        let icon = block.item_texture.as_ref();
        let fog = block.fog.as_ref();
        let art = BlockArt::builder()
            .render(render)
            .textures(textures)
            .part_textures(part_textures)
            .models(self.models("models", &block.models)?)
            .wind(wind)
            .tint(tint)
            .particles(Particles::resolve(
                std::mem::take(&mut block.particles),
                &self.file,
            )?)
            .random_rotation(block.random_rotation)
            .overlay(block.overlay.take().map(|o| self.overlay(o)).transpose()?)
            .fog(
                fog.map(|name| self.colormaps.id(&self.file, "fog", name))
                    .transpose()?,
            )
            .item_texture(
                icon.map(|name| self.file.texture("item_texture", name))
                    .transpose()?,
            )
            .build();
        Ok((shape, art))
    }

    /// Gather what is special about a plant, as far as it needs no IDs.
    fn plant(&self, block: &Block) -> Result<Option<BlockPlant>, ContentError> {
        let file = block.plant.as_ref();
        let potted = block.potted();
        if file.is_none() && !potted {
            return Ok(None);
        }
        let tips = file.map_or(&[][..], |file| &file.tips);
        Ok(Some(
            BlockPlant::builder()
                .potted(potted)
                .tips(self.models("plant.tips", tips)?)
                .build(),
        ))
    }

    /// Resolve the faces of a box model. A plant has none, because it only shows its models.
    fn faces(
        &self,
        shape: ShapeFile,
        kind: ModelKind,
        block: &Block,
    ) -> Result<ItemModel, ContentError> {
        match (shape.shape.is_plant(), &block.textures) {
            (false, Some(textures)) => ModelFile {
                file: &self.file,
                kind,
            }
            .resolve(shape, textures),
            (true, None) => Ok(ItemModel::builder()
                .shape(shape.shape)
                .textures(Default::default())
                .part_textures(Box::new([None]))
                .build()),
            (true, Some(_)) => Err(self
                .file
                .invalid("textures", "a plant shows only its models")),
            (false, None) => {
                Err(self.file.invalid("textures", "missing textures"))
            },
        }
    }

    /// Resolve a tint once before meshing.
    fn tint(&self, tint: Tint) -> Result<BlockTint, ContentError> {
        Ok(BlockTint {
            colormap: self.colormaps.id(
                &self.file,
                "tint.colormap",
                &tint.colormap,
            )?,
            faces: tint.faces.map_or([true; 6], FaceSelector::mask),
        })
    }

    /// Overlay artwork belongs to the mask as a whole, not an individual face.
    fn overlay(
        &self,
        layer: OverlayFile,
    ) -> Result<BlockOverlay, ContentError> {
        Ok(BlockOverlay {
            faces: layer.faces,
            texture: self.file.texture("overlay.texture", &layer.texture)?,
            tint: layer.tint,
        })
    }

    /// Compile the interchangeable models of one field in their listed order.
    fn models(
        &self,
        field: &str,
        names: &[String],
    ) -> Result<Arc<[BlockModel]>, ContentError> {
        names
            .iter()
            .enumerate()
            .map(|(index, name)| {
                let key = format!("{field}[{index}]");
                let file = self.file.model(key, name)?;
                BlockModel::load(&file, ModelLimits::PLANT)
            })
            .collect()
    }
}
