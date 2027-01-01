//! Read who trades with players, and what they sell and buy.
use std::{path::PathBuf, sync::Arc};

use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use super::{
    BlockDef, ContentError, Furniture, ItemId, ItemRegistry,
    def::Remap,
    pack::{Known, PackBook, PackFile},
};
use crate::{BlockId, Quality};

/// Something that a trader sells or buys in some weeks.
#[derive(Debug, Clone, Copy, PartialEq, TypedBuilder)]
pub struct Ware {
    pub item: ItemId,
    /// How many pieces change hands at once.
    pub count: u16,
    /// The usual number of coins for that.
    pub price: u16,
    /// The least and the most times that a week allows it.
    pub lots: [u16; 2],
    /// How often it comes up, compared with the others of the list.
    pub weight: f32,
    #[builder(default)]
    pub quality: Quality,
}

/// One side of a price list, of which every week shows a part.
#[derive(Debug, Clone, PartialEq)]
pub struct Wares {
    /// How many of them a week has. There can be fewer on a server that knows less.
    pub shown: usize,
    pub all: Box<[Ware]>,
}

/// What a trader tells about the land around.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Lead {
    /// The way to the nearest village.
    #[default]
    Village,
    /// The way to an old cellar, which is another one every week.
    Cellar,
}

/// One profession with its price list.
#[derive(Debug, Clone, TypedBuilder)]
pub struct Trader {
    pub code: String,
    /// The blocks in whose place somebody of this profession stands.
    pub posts: Box<[BlockId]>,
    /// The sheet that covers the whole figure.
    pub skin: PathBuf,
    /// What the figure has in the main hand.
    #[builder(default)]
    pub holds: Option<ItemId>,
    /// The money of this trader.
    pub coin: ItemId,
    /// The least and the most coins at the beginning of a week.
    pub purse: [u16; 2],
    /// What this trader knows about the land around.
    pub knows: Lead,
    pub sells: Wares,
    pub buys: Wares,
}

/// Every trader of all packs. Packs can do without any.
#[derive(Debug, Clone, Default)]
pub struct TraderBook(Vec<Arc<Trader>>);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TraderFile {
    code: String,
    posts: Vec<String>,
    skin: String,
    holds: Option<String>,
    coin: String,
    purse: [u16; 2],
    #[serde(default)]
    knows: Lead,
    sells: WaresFile,
    buys: WaresFile,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WaresFile {
    shown: usize,
    all: Vec<WareFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WareFile {
    item: String,
    count: u16,
    price: u16,
    lots: [u16; 2],
    weight: f32,
    #[serde(default)]
    quality: Quality,
}

impl WaresFile {
    /// Link one side of the list. Nobody pays with coins for coins.
    fn link(
        &self,
        side: &str,
        coin: ItemId,
        file: &PackFile<'_>,
        items: &ItemRegistry,
    ) -> Result<Wares, ContentError> {
        file.check([
            (
                (1..=Trader::SHOWN).contains(&self.shown),
                format!("{side}.shown"),
                "expected 1 to 9 wares, which is one row on the screen",
            ),
            (
                (self.shown..=Trader::WARES).contains(&self.all.len()),
                format!("{side}.all"),
                "expected at least as many wares as a week shows, and 64 at the most",
            ),
        ])?;
        let key = |i: usize, field: &str| format!("{side}.all[{i}].{field}");
        let wares = self.all.iter().enumerate().map(|(i, ware)| {
            let item = file.product(&key(i, "item"), &ware.item, items)?;
            let most = items.def(item).map_or(0, |def| def.max_stack);
            let [least, highest] = ware.lots;
            file.check([
                (item != coin, key(i, "item"), "this is the money itself"),
                (
                    (1..=most).contains(&ware.count),
                    key(i, "count"),
                    "expected at least one piece and at most a stack",
                ),
                (
                    (1..=Trader::DEAREST).contains(&ware.price),
                    key(i, "price"),
                    "expected 1 to 1000 coins",
                ),
                (
                    1 <= least && least <= highest && highest <= Trader::LOTS,
                    key(i, "lots"),
                    "expected two growing numbers from 1 to 64",
                ),
                (
                    ware.weight.is_finite() && ware.weight > 0.,
                    key(i, "weight"),
                    "expected a positive finite number",
                ),
                (
                    match ware.quality {
                        Quality::Plain => true,
                        // Whoever buys something takes it in any quality.
                        Quality::Forged => side == "sells" && items
                            .def(item)
                            .is_some_and(|def| def.durability().is_some()),
                        Quality::Fine(_) => false,
                    },
                    key(i, "quality"),
                    "expected \"plain\", or \"forged\" for something on sale that wears",
                ),
            ])?;
            Ok(Ware::builder()
                .item(item)
                .count(ware.count)
                .price(ware.price)
                .lots(ware.lots)
                .weight(ware.weight)
                .quality(ware.quality)
                .build())
        });
        let all = wares.collect::<Result<Box<[_]>, ContentError>>()?;
        file.check_unique(
            &format!("{side}.all"),
            all.iter().map(|it| it.item),
        )?;
        Ok(Wares {
            shown: self.shown,
            all,
        })
    }
}

impl PackBook for TraderBook {
    const DIRECTORY: &'static str = "traders";

    /// Add one profession.
    fn read(
        &mut self,
        file: &PackFile<'_>,
        known: Known<'_>,
    ) -> Result<(), ContentError> {
        let raw: TraderFile = file.read()?;
        let code = file.define("code", &raw.code)?;
        let fresh = self.0.iter().all(|it| it.code != code);
        file.check([
            (fresh, "code", "another trader has this code"),
            (
                !raw.posts.is_empty(),
                "posts",
                "nobody ever meets this trader",
            ),
            (
                raw.purse[0] <= raw.purse[1],
                "purse",
                "expected least and most",
            ),
        ])?;
        let posts = raw.posts.iter().enumerate().map(|(i, name)| {
            let key = format!("posts[{i}]");
            let post = file.block(&key, name, known.blocks)?;
            let used = known.blocks.def(post).and_then(BlockDef::furniture);
            let reason = "expected a block that is the place of a trader";
            file.check([(used == Some(Furniture::Trader), key, reason)])?;
            // A block that turns has an ID for each direction.
            Ok::<_, ContentError>(known.blocks.kind(post))
        });
        let posts = posts.collect::<Result<_, _>>()?;
        let items = known.items;
        let coin = file.product("coin", &raw.coin, items)?;
        // Coins from a trader are always new, so they must not have an age. A deal can bring
        // thousands of them, and whatever finds no room falls down in stacks.
        let plain = items.def(coin).is_some_and(|def| {
            def.food.is_none()
                && def.durability().is_none()
                && def.max_stack >= Trader::CHANGE
        });
        file.check([(
            plain,
            "coin",
            "expected something in stacks of 50 or more that neither spoils nor wears",
        )])?;
        let holds = raw.holds.as_ref();
        let holds = holds.map(|name| file.item("holds", name, items));
        self.0.push(Arc::new(
            Trader::builder()
                .code(code)
                .posts(posts)
                .skin(file.texture("skin", &raw.skin)?)
                .holds(holds.transpose()?)
                .coin(coin)
                .purse(raw.purse)
                .knows(raw.knows)
                .sells(raw.sells.link("sells", coin, file, items)?)
                .buys(raw.buys.link("buys", coin, file, items)?)
                .build(),
        ));
        Ok(())
    }

    /// Leave out what a server lacks, and a trader without any money or place.
    fn remapped(&self, ids: &Remap<'_>) -> Self {
        let traders = self.0.iter().filter_map(|it| it.remapped(ids));
        Self(traders.map(Arc::new).collect())
    }
}

impl Wares {
    /// Translate all wares that both sides know.
    fn remapped(&self, ids: &Remap<'_>) -> Self {
        let all = self.all.iter().filter_map(|&ware| {
            let item = (ids.item)(ware.item)?;
            Some(Ware { item, ..ware })
        });
        Self {
            shown: self.shown,
            all: all.collect(),
        }
    }
}

impl Trader {
    /// The most coins for one lot.
    const DEAREST: u16 = 1000;
    /// The most lots of one ware in a week.
    pub(crate) const LOTS: u16 = 64;
    /// The most wares in one list. Each of them costs a look in every week.
    const WARES: usize = 64;
    /// The least size of a stack of coins.
    const CHANGE: u16 = 50;
    /// The most wares on one side, which is how many slots lie beside each other.
    pub const SHOWN: usize = 9;

    /// Translate everything that this trader has to do with.
    fn remapped(&self, ids: &Remap<'_>) -> Option<Self> {
        let Self {
            code,
            posts,
            skin,
            holds,
            coin,
            purse,
            knows,
            sells,
            buys,
        } = self;
        let posts: Box<[_]> =
            posts.iter().filter_map(|&id| (ids.block)(id)).collect();
        (!posts.is_empty()).then_some(())?;
        Some(
            Self::builder()
                .code(code.clone())
                .posts(posts)
                .skin(skin.clone())
                .holds(holds.and_then(ids.item))
                .coin((ids.item)(*coin)?)
                .purse(*purse)
                .knows(*knows)
                .sells(sells.remapped(ids))
                .buys(buys.remapped(ids))
                .build(),
        )
    }
}

impl TraderBook {
    /// List all professions in the order of the packs.
    pub fn iter(&self) -> impl Iterator<Item = &Arc<Trader>> {
        self.0.iter()
    }

    /// List those who can stand in the place of a block, whichever way it faces.
    pub(crate) fn at(
        &self,
        kind: BlockId,
    ) -> impl Iterator<Item = &Arc<Trader>> {
        self.0.iter().filter(move |it| it.posts.contains(&kind))
    }
}
