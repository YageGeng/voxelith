//! Follow the names of other blocks and items in a block file, once all of them have IDs.
use std::sync::Arc;

use typed_builder::TypedBuilder;

use super::{Block, PartnerFile, PartnerSide, RegrowthFile, SupportFile};
use crate::{
    BlockDef, BlockId, BlockRegistry, BlockShape, BlockSupport, Container,
    ContentError, DropEntry, Face, Flow, Furniture, ItemRegistry, Loot,
    LootEntry, Partner, Regrowth, TagId, content::pack::PackFile,
};

/// A block file whose references to other blocks and items wait until all of them have IDs.
#[derive(Clone, TypedBuilder)]
pub(in crate::content) struct BlockLinks<'a> {
    pub(in crate::content) file: PackFile<'a>,
    // All looks of a file share it.
    pub(in crate::content) block: Arc<Block>,
    /// The codes of all looks from this file, in the order of [`BlockState::looks`].
    #[builder(default, setter(skip))]
    pub(in crate::content) looks: Arc<[String]>,
    /// What this look adds to the code of its file.
    #[builder(default, setter(skip))]
    pub(in crate::content) suffix: String,
}

impl BlockLinks<'_> {
    /// Find all blocks with a tag, whether they have an item or not. The links of all
    /// blocks start behind the air.
    pub(in crate::content) fn tagged(
        all: &[Self],
        tag: &str,
    ) -> Box<[BlockId]> {
        (1..=u16::MAX)
            .map(BlockId)
            .zip(all)
            .filter(|(_, it)| it.block.tags.iter().any(|own| own == tag))
            .map(|(id, _)| id)
            .collect()
    }

    /// Resolve full codes, preserving the offending list index, or a tag of all blocks.
    pub(super) fn link_support(
        &self,
        id: BlockId,
        blocks: &mut BlockRegistry,
        all: &[Self],
    ) -> Result<(), ContentError> {
        let resolve = |codes: &[String], side: &str| {
            let ids = codes.iter().enumerate().map(|(index, code)| {
                // Use the exact code so a missing namespace cannot silently bind locally.
                blocks.id(code).ok_or_else(|| {
                    self.file.invalid(
                        format!("support.{side}[{index}]"),
                        format!("unknown block {code}"),
                    )
                })
            });
            ids.collect::<Result<Box<[_]>, _>>()
        };
        let (key, ids) = match &self.block.support {
            None | Some(SupportFile::Side(_)) => return Ok(()),
            Some(SupportFile::AboveAny { above }) => {
                ("support.above", resolve(above, "above")?)
            },
            Some(SupportFile::BelowTag { below_tag }) => {
                ("support.below_tag", Self::tagged(all, below_tag))
            },
            Some(SupportFile::BelowAny { below }) => {
                ("support.below", resolve(below, "below")?)
            },
        };
        if ids.is_empty() {
            return Err(self.file.invalid(key, "expected at least one block"));
        }
        if self.block.hangs() {
            blocks.def_mut(id).support = Some(BlockSupport::AboveAny(ids));
            return Ok(());
        }
        // Mark the resolved shape so mesh workers and picking use the same waterline.
        let floats = ids.iter().any(|&id| blocks.is_fluid(id));
        let def = blocks.def_mut(id);
        if let BlockShape::Plant { floating, .. } = &mut def.shape {
            *floating = floats;
        }
        def.support = Some(BlockSupport::BelowAny(ids));
        Ok(())
    }

    /// Join both halves of a block after checking the target and its only owner.
    pub(super) fn link_partner(
        &self,
        id: BlockId,
        blocks: &mut BlockRegistry,
    ) -> Result<(), ContentError> {
        let state = self.block.state.as_ref();
        let Some(PartnerFile { block: name, at }) =
            state.and_then(|state| state.partner.as_ref())
        else {
            return Ok(());
        };
        let code = self.look(name);
        let own = blocks.def(id).expect("registered block").code.clone();
        // The name of a file can differ from the code of its block.
        let invalid = |reason: &str| {
            let reason = format!("{own} references {code}: {reason}");
            self.file.invalid("state.partner", reason)
        };
        let other_id =
            blocks.id(&code).ok_or_else(|| invalid("unknown block"))?;
        // Registered IDs are in range, so only a self-reference can alias here.
        let [main, other] = blocks
            .defs
            .get_disjoint_mut([id, other_id].map(|id| usize::from(id.0)))
            .map_err(|_overlap| {
                invalid("a block cannot be its own other half")
            })?;
        if main.shape.is_plant()
            && !(other.shape.is_plant() && other.art.models.is_empty())
        {
            return Err(invalid(
                "the lower half of a plant already shows both blocks",
            ));
        }
        if !other.no_item {
            return Err(invalid("the other half cannot be an item"));
        }
        // Whichever declaration comes second would give one block two partners.
        if main.partner().is_some() || other.partner().is_some() {
            return Err(invalid("a block cannot belong to both of two pairs"));
        }
        let shared = [Furniture::Bed, Furniture::Trader];
        let used = main.furniture().filter(|it| shared.contains(it));
        if used.is_some() && other.furniture().is_some() {
            return Err(invalid(
                "the other half of a bed or a trader cannot have state.furniture of its own",
            ));
        }
        let side = match at {
            PartnerSide::Up => {
                // Even a negotiated registry without the lower half keeps this rule.
                other.support = Some(BlockSupport::BelowAny(Box::new([id])));
                Face::Up
            },
            PartnerSide::Front => main.facing().unwrap_or_default().into(),
        };
        main.state_mut().partner = Some(Partner {
            block: other_id,
            side,
        });
        let bedding = main.bedding();
        let other = other.state_mut();
        other.partner = Some(Partner {
            block: id,
            side: side.opposite(),
        });
        other.furniture = other.furniture.or(used);
        other.bedding = bedding;
        Ok(())
    }

    /// Let two blocks turn into each other, together with their other halves.
    pub(super) fn link_toggle(
        &self,
        id: BlockId,
        blocks: &mut BlockRegistry,
    ) -> Result<(), ContentError> {
        let state = self.block.state.as_ref();
        let Some(name) = state.and_then(|state| state.toggles.as_ref()) else {
            return Ok(());
        };
        let code = self.look(name);
        let invalid = |reason: &str| {
            let reason = format!("{code}: {reason}");
            self.file.invalid("state.toggles", reason)
        };
        let other = blocks.id(&code).ok_or_else(|| invalid("unknown block"))?;
        let halves =
            [id, other].map(|id| blocks.def(id).and_then(BlockDef::partner));
        let pairs = match halves {
            [None, None] => vec![(id, other)],
            [Some(a), Some(b)] if a.side == b.side => {
                vec![(id, other), (a.block, b.block)]
            },
            _ => return Err(invalid("expected a block of the same size")),
        };
        for (a, b) in pairs {
            for (from, into) in [(a, b), (b, a)] {
                let state = blocks.def_mut(from).state_mut();
                if from == into || state.toggles.is_some() {
                    return Err(invalid("expected one other look for each"));
                }
                state.toggles = Some(into);
            }
        }
        Ok(())
    }

    /// Let players put a block down on end as well, and give that look its text and its item.
    pub(super) fn link_upright(
        &self,
        id: BlockId,
        blocks: &mut BlockRegistry,
    ) -> Result<(), ContentError> {
        let state = self.block.state.as_ref();
        let Some(name) = state.and_then(|state| state.upright.as_ref()) else {
            return Ok(());
        };
        let other = self.file.block("state.upright", name, blocks)?;
        let family = blocks.def(id).map(|def| def.family().to_owned());
        let def = blocks.def_mut(other);
        let owner = def.state.as_ref().and_then(|it| it.look_of.as_ref());
        self.file.check([
            (
                owner.is_none() || owner == family.as_ref(),
                "state.upright",
                "another block already stands up as this one",
            ),
            (
                def.no_item && def.facing().is_none(),
                "state.upright",
                "expected a block without an item or a facing",
            ),
            (
                state.is_some_and(|state| state.facing),
                "state.upright",
                "only a block with a facing lies down",
            ),
        ])?;
        def.state_mut().look_of = family;
        blocks.def_mut(id).state_mut().upright = Some(other);
        Ok(())
    }

    /// Join a channel or an open gate with its look full of water. The shut gate of the pair
    /// keeps the water back, and opens for both of them.
    pub(super) fn link_flow(
        &self,
        id: BlockId,
        blocks: &mut BlockRegistry,
    ) -> Result<(), ContentError> {
        let state = self.block.state.as_ref();
        let Some(name) = state.and_then(|state| state.fills.as_ref()) else {
            return Ok(());
        };
        let code = self.look(name);
        let invalid = |reason: &str| {
            let reason = format!("{code}: {reason}");
            self.file.invalid("state.fills", reason)
        };
        let wet = blocks.id(&code).ok_or_else(|| invalid("unknown block"))?;
        let known = &*blocks;
        let group = |id| known.def(id)?.state.as_ref()?.connects.as_deref();
        let solid = |id| known.def(id).is_some_and(|def| def.solid);
        if id == wet || group(id).is_none() || group(id) != group(wet) {
            return Err(invalid("expected another block that joins the same"));
        }
        if !solid(id) || !solid(wet) {
            return Err(invalid("expected two solid blocks"));
        }
        let shut = blocks.def(id).and_then(BlockDef::toggles);
        for (one, flow) in [(id, Flow::Dry(wet)), (wet, Flow::Wet(id))]
            .into_iter()
            .chain(shut.map(|shut| (shut, Flow::Shut)))
        {
            let state = blocks.def_mut(one).state_mut();
            if state.flow.replace(flow).is_some() {
                return Err(invalid("expected one other look for each"));
            }
        }
        if let Some(shut) = shut {
            let state = blocks.def_mut(wet).state_mut();
            if state.toggles.replace(shut).is_some() {
                return Err(invalid("only the empty look says what it opens"));
            }
        }
        Ok(())
    }

    /// Name the block of this pack that has the same direction as this one.
    fn look(&self, name: &str) -> String {
        self.file.code(&format!("{name}{}", self.suffix))
    }

    /// Resolve what a block or a plant turns into with time.
    fn regrowth(
        &self,
        key: &str,
        file: &RegrowthFile,
        blocks: &BlockRegistry,
    ) -> Result<Regrowth, ContentError> {
        let find = |field, name| {
            self.file.block(format!("{key}.{field}"), name, blocks)
        };
        let dead = file.withers_into.as_ref();
        Ok(Regrowth {
            into: find("into", &file.into)?,
            days: file.days,
            withers_into: dead
                .map(|dead| find("withers_into", dead))
                .transpose()?,
        })
    }

    /// Resolve a plant and its stub, which can come in either order.
    pub(super) fn link_stub(
        &self,
        id: BlockId,
        blocks: &mut BlockRegistry,
    ) -> Result<(), ContentError> {
        if let Some(file) = &self.block.becomes {
            let growth = self.regrowth("becomes", file, blocks)?;
            blocks.def_mut(id).becomes = Some(growth);
        }
        let Some(file) = &self.block.plant else {
            return Ok(());
        };
        if let Some(name) = &file.cut_into {
            let stub = self.file.block("plant.cut_into", name, blocks)?;
            let plant = blocks.def_mut(id).plant_mut();
            plant.cut_into = Some(stub);
        }
        if let Some(growth) = &file.regrows {
            let growth = self.regrowth("plant.regrows", growth, blocks)?;
            let plant = blocks.def_mut(id).plant_mut();
            plant.regrows = Some(growth);
        }
        Ok(())
    }

    /// Require that a plant and its stub name each other and suit the same places.
    pub(super) fn check_stub(
        &self,
        id: BlockId,
        def: &BlockDef,
        blocks: &BlockRegistry,
    ) -> Result<(), ContentError> {
        let linked = |other| blocks.def(other).expect("linked block");
        let cut_into = |def: &BlockDef| def.plant.as_ref()?.cut_into;
        if let Some(stub) = cut_into(def).map(linked)
            && (stub.regrows().map(|growth| growth.into) != Some(id)
                || !stub.shape.is_plant()
                || stub.water != def.water
                || stub.support != def.support)
        {
            return Err(self.file.invalid(
                "plant.cut_into",
                "expected a plant for the same places that regrows into this block",
            ));
        }
        if let Some(growth) = def.regrows()
            && growth.withers_into.is_none()
            && cut_into(linked(growth.into)) != Some(id)
        {
            return Err(self.file.invalid(
                "plant.regrows.into",
                "expected a plant that is cut into this block",
            ));
        }
        Ok(())
    }

    /// Resolve what tools make of a block, which has to be as plain as the result.
    pub(super) fn link_work(
        &self,
        id: BlockId,
        blocks: &mut BlockRegistry,
    ) -> Result<(), ContentError> {
        let Some(craft) = &self.block.craft else {
            return Ok(());
        };
        let plain = |id| blocks.def(id).is_some_and(BlockDef::is_plain);
        let worked = craft.worked.iter().map(|(&tool, name)| {
            let into = self.file.block("craft.worked", name, blocks)?;
            if into == id || !plain(id) || !plain(into) {
                let reason = format!(
                    "{name}: expected two different full blocks without contents"
                );
                return Err(self.file.invalid("craft.worked", reason));
            }
            Ok((tool, into))
        });
        let worked = worked.collect::<Result<_, _>>()?;
        blocks.def_mut(id).craft_mut().worked = worked;
        Ok(())
    }

    /// Find the groups that the two halves of a container are for.
    pub(in crate::content) fn sections(
        &self,
        items: &ItemRegistry,
    ) -> Result<Option<[TagId; 2]>, ContentError> {
        let file = self.block.container.as_ref();
        let Some([first, second]) =
            file.and_then(|file| file.sections.as_ref())
        else {
            return Ok(None);
        };
        // The slots on the back take anything.
        if file.is_some_and(|file| Container::from(file).carried) {
            return Err(self.file.invalid(
                "container.sections",
                "expected a container that stays where it is",
            ));
        }
        if file.is_some_and(|file| Container::from(file).rows() != 2) {
            return Err(self.file.invalid(
                "container.sections",
                "expected one row of slots for each group",
            ));
        }
        let tag = |index, name: &str| {
            let key = format!("container.sections[{index}]");
            self.file.tag(key, name, items)
        };
        Ok(Some([tag(0, first)?, tag(1, second)?]))
    }

    /// Resolve explicit drops or let the block drop itself.
    pub(in crate::content) fn drops(
        &self,
        def: &BlockDef,
        items: &ItemRegistry,
    ) -> Result<Vec<DropEntry>, ContentError> {
        let Some(drops) = &self.block.drops else {
            // A state without an inventory form has nothing to drop.
            let own = items.id(def.family()).map(DropEntry::one);
            return Ok(own.into_iter().collect());
        };
        drops
            .iter()
            .enumerate()
            .map(|(index, drop)| {
                let key = |field| format!("drops[{index}].{field}");
                let [min, max] = drop.count;
                if min == 0 || min > max {
                    return Err(self
                        .file
                        .invalid(key("count"), "expected 1 <= min <= max"));
                }
                if !(0.0..=1.0).contains(&drop.chance) {
                    return Err(self.file.invalid(
                        key("chance"),
                        "expected probability in 0..=1",
                    ));
                }
                Ok(DropEntry::builder()
                    .item(self.file.product(&key("item"), &drop.item, items)?)
                    .count(min..=max)
                    .chance(drop.chance)
                    .tool(drop.tool)
                    .unless(drop.unless)
                    .seed(drop.seed)
                    .build())
            })
            .collect()
    }

    /// Resolve what somebody has left inside.
    pub(in crate::content) fn loot(
        &self,
        items: &ItemRegistry,
    ) -> Result<Option<Loot>, ContentError> {
        let Some(loot) = &self.block.loot else {
            return Ok(None);
        };
        let file = &self.file;
        let count = loot.entries.len();
        if !(1..=Loot::MOST_ENTRIES).contains(&count) {
            return Err(file.invalid("loot.entries", "expected 1 to 16"));
        }
        // Nothing comes out twice, so there has to be something left for every draw.
        let [least, most] = loot.draws;
        if least == 0
            || least > most
            || most > Loot::MOST_DRAWS
            || usize::from(most) > count
        {
            return Err(file.invalid(
                "loot.draws",
                "expected 1 <= min <= max, at most 4 and one entry for each",
            ));
        }
        let entries = loot.entries.iter().enumerate().map(|(index, entry)| {
            let key = |field| format!("loot.entries[{index}].{field}");
            let [min, max] = entry.count;
            if min == 0 || min > max {
                return Err(
                    file.invalid(key("count"), "expected 1 <= min <= max")
                );
            }
            if entry.weight == 0 {
                return Err(
                    file.invalid(key("weight"), "expected a positive weight")
                );
            }
            Ok(LootEntry {
                item: file.product(&key("item"), &entry.item, items)?,
                count: min..=max,
                weight: entry.weight,
            })
        });
        let entries = entries.collect::<Result<Box<[_]>, _>>()?;
        file.check_unique("loot.entries", entries.iter().map(|it| it.item))?;
        Ok(Some(Loot {
            draws: least..=most,
            entries,
        }))
    }
}
