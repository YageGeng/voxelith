//! Read which items hold two pulleys together, and how well.
use std::sync::Arc;

use glam::IVec3;
use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{
    BlockModel, ContentError, ItemId, Quotable,
    card::ModelLimits,
    def::Remap,
    index::{Book, Entry},
    pack::{Known, PackBook, PackFile},
};
use crate::Strap;

/// One kind of belt or chain.
#[derive(Debug, Clone, TypedBuilder)]
pub struct StrapKind {
    item: ItemId,
    /// See [`Strap::loss`] and the fields after it.
    pub loss: f32,
    pub limit: f32,
    slips: bool,
    /// One block of it, which lies from the north to the south.
    pub strand: Arc<BlockModel>,
    /// What lies around a pulley, whose shaft runs from the north to the south.
    pub ring: Arc<BlockModel>,
}

/// Everything that goes around pulleys, by its item. Packs can do without any.
pub type StrapBook = Book<StrapKind>;

impl Entry for StrapKind {
    /// Finds the only entry of an item.
    fn keys(&self) -> impl Iterator<Item = u16> {
        std::iter::once(self.item.0)
    }

    /// Follow the item.
    fn remapped(&self, ids: &Remap<'_>) -> Option<Self> {
        let strap = Self::builder()
            .item((ids.item)(self.item)?)
            .loss(self.loss)
            .limit(self.limit)
            .slips(self.slips);
        let strap = strap.strand(Arc::clone(&self.strand));
        Some(strap.ring(Arc::clone(&self.ring)).build())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StrapFile {
    item: String,
    loss: f32,
    limit: f32,
    /// Whether it slips under too much torque. Anything else breaks.
    #[serde(default)]
    slips: bool,
    strand: String,
    ring: String,
}

impl StrapBook {
    /// Look up an item that goes around pulleys.
    pub fn kind(&self, item: ItemId) -> Option<&StrapKind> {
        self.first_about(item.0)
    }

    /// Tell how a strap of this item works that goes this way.
    pub fn strap(&self, item: ItemId, way: IVec3) -> Option<Strap> {
        let kind = self.kind(item)?;
        let strap = Strap::builder().way(way).item(item).loss(kind.loss);
        Some(strap.limit(kind.limit).slips(kind.slips).build())
    }

    /// List everything that somebody has to draw.
    pub fn models(&self) -> impl Iterator<Item = &Arc<BlockModel>> {
        let kinds = self.all().iter();
        kinds.flat_map(|it| [&it.strand, &it.ring])
    }
}

impl PackBook for StrapBook {
    const DIRECTORY: &'static str = "straps";

    /// Leave out the straps whose item the server does not know.
    fn remapped(&self, ids: &Remap<'_>) -> Self {
        Book::remapped(self, ids)
    }

    /// Add one kind of strap.
    fn read(
        &mut self,
        file: &PackFile<'_>,
        known: Known<'_>,
    ) -> Result<(), ContentError> {
        let raw: StrapFile = file.read()?;
        let item = file.item("item", &raw.item, known.items)?;
        let def = known.items.def(item);
        file.check([
            (
                self.kind(item).is_none(),
                "item",
                "another file already makes a strap of this",
            ),
            (
                def.is_some_and(|def| {
                    def.block.is_none()
                        && def.is_uniform()
                        && def.max_stack >= Strap::MOST_PIECES
                }),
                "item",
                "expected an item that stacks and is no block",
            ),
            (
                (0. ..0.5).contains(&raw.loss),
                "loss",
                "expected a share below one half",
            ),
            (
                raw.limit.is_finite() && raw.limit > 0.,
                "limit",
                "expected a torque above zero",
            ),
        ])?;
        let model = |key: &str, name: &str| {
            let file = file.model(key, name)?;
            BlockModel::load(&file, ModelLimits::MOVING).map(Arc::new)
        };
        self.push(
            StrapKind::builder()
                .item(item)
                .loss(raw.loss)
                .limit(raw.limit)
                .slips(raw.slips)
                .strand(model("strand", &raw.strand)?)
                .ring(model("ring", &raw.ring)?)
                .build(),
        );
        Ok(())
    }
}

impl Quotable for StrapKind {
    /// Tell the numbers of this very strap.
    fn quote(&self, field: &str) -> Option<String> {
        match field {
            "limit" => Some(self.limit.to_string()),
            "loss" => Some(Self::percent(self.loss).to_string()),
            _ => None,
        }
    }
}
