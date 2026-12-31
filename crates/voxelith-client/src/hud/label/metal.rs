//! Tell how a kiln of firewood, a forge or a mould gets on, and what to do there next.
use bevy::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, BloomeryStop, CharStage, Charring, CoverFlaw, Embers,
    Face, Firmness, Forge, Hearth, Hot, ItemStack, Load, Melt, Smoulder,
};
use voxelith_protocol::FirePit;

use super::{Insight, Label};

/// What there is to know about the pile under the crosshair and the kiln around it.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
pub(in crate::hud) struct KilnNews {
    pub(super) pos: BlockPos,
    pub(super) block: BlockId,
    /// Nothing before the pile burns.
    #[builder(default)]
    pub(super) pile: Option<Smoulder>,
    /// The nearest pile with a leak, the side of it and the reason.
    #[builder(default)]
    pub(super) flaw: Option<((BlockPos, Face), CoverFlaw)>,
    pub(super) unknown: bool,
    pub(super) hollow: bool,
}

/// What there is to know about the mould under the crosshair, in the steps that people see.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
pub(in crate::hud) struct MouldNews {
    pub(super) block: BlockId,
    pub(super) uses: u16,
    pub(super) most: u16,
    #[builder(default)]
    pub(super) melt: Option<Melt<voxelith_core::ItemId>>,
    pub(super) degrees: u16,
    pub(super) firmness: Firmness,
    /// The tenths of an hour until a full one is hard.
    pub(super) tenths: u16,
}

impl Label<'_> {
    /// Describe a pile of firewood, from the first bundle to the last ash.
    pub(super) fn pile(&self) -> Option<Vec<String>> {
        let Insight::Kiln(news) = self.insight else {
            return None;
        };
        let locale = self.locale;
        let charring = self.content.fire?.charring?;
        let mut parts = vec![self.block(news.block)?];
        let logs = match (charring.logs(news.block), news.pile) {
            (Some(logs), _) => Some(logs),
            (None, pile) => pile.map(|pile| pile.logs),
        };
        if let Some(logs) = logs {
            let count = [("count", logs.to_string())];
            parts.push(locale.format("pile.logs", &count));
        }
        let Some(pile) = news.pile else {
            if charring.grown(news.block).is_some() {
                let left = logs.map(|logs| Charring::FULL - logs)?;
                let count = [("count", left.to_string())];
                parts.push(locale.format("pile.more", &count));
            }
            // A burning one has nothing to tell before its replica arrives.
            if charring.logs(news.block).is_some() {
                parts.push(locale.text("kiln.light").to_owned());
            }
            return Some(parts);
        };
        if let Some(((at, side), flaw)) = news.flaw {
            // Above and below a pile read better than the plain sides.
            let side = match side {
                Face::Up => "pile.above",
                Face::Down => "pile.below",
                side => side.key(),
            };
            let side = [("side", locale.text(side).to_owned())];
            let mut flaw = locale.format(
                match flaw {
                    CoverFlaw::Air => "pile.air",
                    CoverFlaw::Unfit => "pile.unfit",
                    CoverFlaw::Unlit => "pile.unlit",
                },
                &side,
            );
            let away = (at.0 - news.pos.0).abs().element_sum();
            if away > 0 {
                let args = [("count", away.to_string()), ("flaw", flaw)];
                flaw = locale.format("pile.far", &args);
            }
            parts.push(flaw);
        } else if news.unknown {
            parts.push(locale.text("pile.hidden").to_owned());
        }
        let hours = [("hours", format!("{:.1}", pile.hours()))];
        parts.push(locale.format("pile.hours", &hours));
        let best = [("hours", Smoulder::BEST.to_string())];
        match pile.stage() {
            _ if pile.hours() < Smoulder::RIPE => {
                parts.push(locale.format("pile.best", &best));
            },
            CharStage::Late => {
                parts.push(locale.text("pile.late").to_owned());
            },
            _ => {},
        }
        let [charcoal, _] = pile.yields();
        parts.push(if charcoal > 0 {
            let count = [("count", charcoal.to_string())];
            locale.format("pile.now", &count)
        } else {
            locale.text("pile.raw").to_owned()
        });
        if news.hollow {
            parts.push(locale.text("pile.hollow").to_owned());
        }
        Some(parts)
    }

    /// Name the metal in a mould with its amount.
    fn metal(
        &self,
        melt: &Melt<voxelith_core::ItemId>,
        most: u16,
    ) -> Option<String> {
        let metal = self.content.items.def(melt.metal)?;
        let args = [
            ("metal", self.locale.ingredient(metal).to_owned()),
            ("units", melt.units.to_string()),
            ("most", most.to_string()),
        ];
        Some(self.locale.format("metal.units", &args))
    }

    /// Describe what lies in the coals, and how far it is from flowing.
    pub(super) fn forge(
        &self,
        lit: bool,
        pit: &FirePit,
    ) -> Option<Vec<String>> {
        let (content, locale) = (self.content, self.locale);
        let forge = pit.forge?;
        let mut parts = Vec::new();
        if pit.fuel_minutes > 0 {
            let hours = Self::hours(pit.fuel_minutes);
            parts.push(locale.format("forge.fuel", &hours));
        }
        if !lit {
            let key = if pit.fuel_minutes > 0 {
                "kiln.light"
            } else {
                "forge.start"
            };
            parts.push(locale.text(key).to_owned());
        }
        let Some(work) = forge.work else {
            parts.push(locale.text("forge.empty").to_owned());
            return Some(parts);
        };
        let def = content.items.def(work.item)?;
        let metals = &content.metals;
        let degrees = [("degrees", forge.degrees.to_string())];
        let (wanted, melts) = match (work.load, def.crucible) {
            (Some(Load::Melt(blend)), Some(most)) => {
                parts.extend(locale.blend(&blend, most.units, content)?);
                (metals.molten(&blend)?.melts, true)
            },
            (_, Some(_)) => {
                parts.push(locale.item(def).to_owned());
                parts.push(locale.format("forge.degrees", &degrees));
                parts.push(locale.text("forge.fill").to_owned());
                parts.extend(self.too_hot(forge.degrees));
                return Some(parts);
            },
            _ => {
                let name = locale.item(def);
                parts.push(format!("{name} ×{}", work.count));
                parts.extend(self.heated(&work, &forge, lit));
                (content.heats(work.item)?.forges(), false)
            },
        };
        parts.push(locale.format("forge.degrees", &degrees));
        if lit && forge.blown {
            parts.push(locale.text("forge.blown").to_owned());
        }
        let pours = wanted.saturating_add(Forge::TO_POUR);
        // Whoever waits for more heat over still coals waits for nothing.
        let Embers { burns, rests, .. } = forge.embers;
        let scant = lit
            && !melts
            && !forge.blown
            && rests < wanted + Self::SCANT
            && forge.degrees.abs_diff(rests) <= Self::NEAR;
        if scant {
            let degrees = [("degrees", rests.to_string())];
            parts.push(locale.format("forge.rest", &degrees));
        } else if !melts && forge.degrees >= wanted {
            parts.push(locale.text("forge.glows").to_owned());
        } else if melts && forge.degrees >= pours {
            parts.push(locale.text("forge.liquid").to_owned());
        } else if melts
            && lit
            && burns < pours
            && forge.degrees.saturating_add(Self::NEAR) >= burns
        {
            let degrees = [("degrees", burns.to_string())];
            parts.push(locale.format("forge.utmost", &degrees));
        } else if melts && forge.degrees >= wanted {
            let left = pours - forge.degrees;
            let left = [("degrees", left.to_string())];
            parts.push(locale.format("forge.melted", &left));
        } else if melts {
            let left = wanted - forge.degrees;
            let left = [("degrees", left.to_string())];
            parts.push(locale.format("forge.needs", &left));
        }
        parts.extend(self.too_hot(forge.degrees));
        Some(parts)
    }

    /// So few degrees more than a hammer needs are gone after a blow or two.
    const SCANT: u16 = 100;
    /// How far below its end the heat of a piece may look.
    const NEAR: u16 = 5;

    /// Tell what is in a furnace, and what to do there next.
    pub(super) fn bloomery(
        &self,
        lit: bool,
        pit: &FirePit,
    ) -> Option<Vec<String>> {
        let (content, locale) = (self.content, self.locale);
        let text = |key| locale.text(key).to_owned();
        let inside = pit.bloomery?;
        let def = content.fire.as_ref()?.bloomery?;
        let name =
            |item| Some(locale.item(content.items.def(item)?).to_owned());
        let mut parts = Vec::new();
        if let Some(blooms) = inside.blooms {
            let Insight::Blooms(degrees) = self.insight else {
                return Some(parts);
            };
            let args = [
                ("name", name(blooms.item)?),
                ("count", blooms.count.to_string()),
                ("degrees", degrees.to_string()),
            ];
            parts.push(locale.format("bloomery.ready", &args));
            let warning = self.too_hot(degrees);
            parts.push(warning.unwrap_or_else(|| text("bloomery.take")));
            return Some(parts);
        }
        let batch = inside.batch(content);
        if lit {
            let hours = Self::hours(pit.fuel_minutes);
            parts.push(locale.format("bloomery.left", &hours));
            let count = [("count", batch.to_string())];
            parts.push(locale.format("bloomery.makes", &count));
            return Some(parts);
        }
        let charge = inside.ore.map_or(0, |ore| {
            let metal = content.metals.blooming(ore.item);
            metal.map_or(0, |(metal, _)| metal.charge())
        });
        for (stack, most) in
            [(inside.ore, def.batch * charge), (inside.coal, def.batch)]
        {
            let Some(stack) = stack else {
                continue;
            };
            let args = [
                ("name", name(stack.item)?),
                ("count", stack.count.to_string()),
                ("most", most.to_string()),
            ];
            parts.push(locale.format("bloomery.holds", &args));
        }
        if batch > 0 {
            let count = [("count", batch.to_string())];
            parts.push(locale.format("bloomery.makes", &count));
        }
        let short = |ore: ItemStack| {
            let count = charge.saturating_sub(ore.count);
            let args =
                [("name", name(ore.item)?), ("count", count.to_string())];
            (count > 0).then(|| locale.format("bloomery.more", &args))
        };
        parts.push(if !pit.chimney {
            text(BloomeryStop::Chimney.key())
        } else if inside.hours_left > 0. {
            text("bloomery.paused")
        } else if batch > 0 {
            text("kiln.light")
        } else if let Some(ore) = inside.ore {
            // Fuel that another pack has made too weak only comes out by hand.
            let fuel = if inside.coal.is_some() {
                "bloomery.unload"
            } else {
                "bloomery.fuel"
            };
            short(ore).unwrap_or_else(|| text(fuel))
        } else if inside.coal.is_some() {
            text("bloomery.ore")
        } else {
            text("bloomery.empty")
        });
        Some(parts)
    }

    /// Warn bare hands of something hot.
    pub(super) fn too_hot(&self, degrees: u16) -> Option<String> {
        let tongs = self.player.inventory.has_tongs(&self.content.items);
        let warm = f64::from(degrees) > Hot::TOUCH;
        (warm && !tongs).then(|| self.locale.text("forge.tongs").to_owned())
    }

    /// Tell whoever wants to melt metal over burning wood that it never gets hot enough in a
    /// hearth of this kind.
    pub(super) fn too_cold(&self, kind: Hearth) -> Option<String> {
        let content = self.content;
        let bags = &self.player.inventory;
        let held = bags.held(bags.main_hand())?;
        content.items.def(held.item)?.crucible?;
        let fire = content.fire.as_ref()?.def(kind)?.degrees;
        let known = held.blend().and_then(|it| content.metals.molten(&it));
        let known = known.map(|it| (it.metal, it.melts));
        // An empty crucible is there for the first metal that players make anything of.
        let first = || {
            let metals = content.metals.all().iter();
            let mut pure = metals.filter(|it| {
                it.billet.is_some()
                    && it.alloy.is_empty()
                    && it.spoils.is_none()
            });
            pure.next().map(|it| (it, it.melts))
        };
        let (metal, melts) = known.or_else(first)?;
        let name = content.items.def(metal.ingot)?;
        let name = self.locale.ingredient(name);
        (melts > fire).then(|| {
            let args = [
                ("fire", fire.to_string()),
                ("metal", name.to_owned()),
                ("melts", melts.to_string()),
            ];
            self.locale.format("pit.too_cold", &args)
        })
    }

    /// Describe a mould and the metal in it.
    pub(super) fn mould(&self) -> Option<Vec<String>> {
        let Insight::Mould(news) = self.insight else {
            return None;
        };
        let locale = self.locale;
        let casting = self.content.castings.get(news.block)?;
        let mut parts = vec![self.block(news.block)?];
        if let Some(melt) = news.melt {
            parts.push(self.metal(&melt, casting.units)?);
            let left = casting.units.saturating_sub(melt.units);
            if left > 0 {
                let units = [("units", left.to_string())];
                parts.push(locale.format("mould.short", &units));
            } else if news.firmness == Firmness::Hard {
                parts.push(locale.text("mould.ready").to_owned());
            } else {
                let degrees = [("degrees", news.degrees.to_string())];
                parts.push(locale.format("metal.degrees", &degrees));
                parts.push(locale.text(news.firmness.key()).to_owned());
                let hours = f32::from(news.tenths) / 10.;
                let hours = [("hours", format!("{hours:.1}"))];
                parts.push(locale.format("mould.cools", &hours));
            }
        } else {
            parts.push(locale.text("mould.empty").to_owned());
        }
        if news.uses < news.most {
            let count = [("count", news.uses.to_string())];
            parts.push(locale.format("mould.uses", &count));
        }
        Some(parts)
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, sync::Arc, time::Duration};

    use bevy::time::TimeUpdateStrategy;
    use voxelith_core::{
        Bloomery, Cast, Chamber, ChunkPos, Dome, DomeDef, Embers, HeldSlot,
        ItemId, ItemStack, MasonryFlaw,
    };
    use voxelith_protocol::{CastChanged, ForgeWork, TerrainEvent};

    use super::*;
    use crate::{
        ClientContent, ClientInventory, climate::ClientClock,
        hud::selection::SelectionPanel, interaction::Aim, tests::Harness,
    };

    /// A session with labels in Chinese, and short names for what is in it.
    struct Workshop(Harness);

    impl Workshop {
        const AT: BlockPos = BlockPos(IVec3::new(7, 7, 9));

        /// Look up how hot some coal gets.
        fn embers(&self, code: &str) -> Embers {
            let content = &self.0.0.world().resource::<ClientContent>().0;
            let def = content.items.def(self.item(code)).unwrap();
            def.coal.expect(code).embers
        }

        /// Stand in a layer of air.
        fn new() -> Self {
            let mut session = Harness::bundled(None);
            session.block(ChunkPos(IVec3::ZERO), BlockId::AIR);
            let world = session.0.world_mut();
            world.insert_resource(crate::i18n::Lang::bundled());
            world.resource_mut::<crate::Settings>().language = "zh_cn".into();
            session.0.update();
            Self(session)
        }

        /// Look up an item of the shipped pack.
        fn item(&self, code: &str) -> ItemId {
            let content = &self.0.0.world().resource::<ClientContent>().0;
            content.items.id(&format!("base:{code}")).expect(code)
        }

        /// Put a block down beside the usual place.
        fn put(&mut self, step: IVec3, code: &str) -> BlockId {
            let world = self.0.0.world_mut();
            let content = Arc::clone(&world.resource::<ClientContent>().0);
            let block = match code {
                "air" => BlockId::AIR,
                code => content.blocks.id(&format!("base:{code}")).unwrap(),
            };
            let pos = BlockPos(Self::AT.0 + step);
            world.write_message(Harness::edit(pos, block));
            block
        }

        /// Aim at something and read the label.
        fn read(&mut self, aim: Aim) -> String {
            for _ in 0..3 {
                self.0.0.insert_resource(aim);
                self.0.0.update();
            }
            let world = self.0.0.world_mut();
            world.insert_resource(aim);
            world
                .run_system_cached(super::super::Insight::update)
                .unwrap();
            world.run_system_cached(SelectionPanel::update).unwrap();
            SelectionPanel::shown(&mut self.0.0)
        }
    }

    /// A kiln names its leak, its hours and what somebody would find in it.
    #[test]
    fn kilns_tell_what_is_missing() {
        let mut shop = Workshop::new();
        // A kiln is looked over only twice per second.
        let step = Duration::from_millis(250);
        let step = TimeUpdateStrategy::ManualDuration(step);
        shop.0.0.insert_resource(step);
        for step in
            [IVec3::NEG_Y, IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z]
        {
            shop.put(step, "rammed-earth");
        }
        let block = shop.put(IVec3::ZERO, "firewood-pile-2");
        let (pos, buried) = (Workshop::AT, false);
        let cold = shop.read(Aim::Pile { pos, block, buried });
        assert_eq!(cold, "柴火堆 · 16 根柴火 · 再放 16 根 · 用火把或弓钻点火");
        let block = shop.put(IVec3::ZERO, "firewood-pile-lit");
        let pile = Smoulder::builder().logs(32).charred(3 * 36_000);
        let pit = FirePit::builder().pos(pos).fuel_minutes(0);
        let pit = pit.pile(Some(pile.open(false).build())).build();
        let fire = shop.0.0.world_mut().spawn(pit).id();
        let aim = Aim::Pile { pos, block, buried };
        let name = "烧着的柴火堆 · 32 根柴火";
        let raw = "闷了 3.0 小时 · 闷满 18 小时最好 · 现在打开还是柴火";
        for (lid, leak) in [
            ("air", "顶上漏气，用泥土或石头封上 · "),
            ("planks", "顶上挡不住气，换成泥土或石头 · "),
            ("cobblestone", ""),
        ] {
            shop.put(IVec3::Y, lid);
            assert_eq!(shop.read(aim), format!("{name} · {leak}{raw}"));
        }
        for (hours, expected) in [
            (18, "闷了 18.0 小时 · 现在打开得 6 块木炭"),
            (
                30,
                "闷了 30.0 小时 · 过了最好的时候，正在变成灰 · 现在打开得 4 块木炭",
            ),
        ] {
            let world = shop.0.0.world_mut();
            let mut pit = world.get_mut::<FirePit>(fire).unwrap();
            let pile = pit.pile.as_mut().unwrap();
            pile.charred = hours * 36_000;
            // The label of the cover is the same.
            let buried = true;
            let text = shop.read(Aim::Pile { pos, block, buried });
            assert_eq!(text, format!("{name} · {expected}"));
        }
    }

    /// A forge tells how much heat is missing and what the hands need, and a fire pit why it
    /// never will do.
    #[test]
    fn fires_tell_their_heat() {
        let mut shop = Workshop::new();
        let pos = Workshop::AT;
        let metal = shop.item("copper-ingot");
        let crucible = |units: u16| {
            ItemStack::builder()
                .item(shop.item("crucible"))
                .count(1)
                .load(
                    (units > 0)
                        .then_some(Load::Melt(Melt { metal, units }.into())),
                )
                .build()
        };
        let [empty, full] = [0, 100].map(crucible);
        let ingots = ItemStack::builder().item(metal).count(2).build();
        let embers = shop.embers("charcoal");
        let forge = |lit, fuel, work, degrees| {
            let forge = ForgeWork::builder().work(work).degrees(degrees);
            let forge = Some(forge.embers(embers).build());
            let pit = FirePit::builder().pos(pos).fuel_minutes(fuel);
            Aim::Pit {
                pos,
                kind: Hearth::Forge,
                lit,
                replica: Some(pit.forge(forge).build()),
            }
        };
        // Over lignite copper melts, but never gets hot enough to pour at leisure.
        let weak_work = ForgeWork::builder().work(Some(full)).degrees(1100);
        let weak_work = weak_work.embers(shop.embers("lignite")).build();
        let weak = FirePit::builder().pos(pos).fuel_minutes(60);
        let weak = weak.forge(Some(weak_work)).build();
        for (aim, expected) in [
            (
                forge(false, 0, None, 20),
                "加木炭或煤，再点火 · 里面是空的，放坩埚或锭",
            ),
            (
                forge(true, 60, Some(empty), 300),
                "炭还能烧 1.0 小时 · 坩埚 · 300°C · 坩埚是空的，手拿矿粒加进去 · 太烫了，副手拿木钳再夹",
            ),
            (
                forge(true, 60, Some(full), 900),
                "炭还能烧 1.0 小时 · 铜 100 / 200 单位 · 900°C · 还差 184°C 化开 · 太烫了，副手拿木钳再夹",
            ),
            (
                forge(true, 60, Some(full), 1085),
                "炭还能烧 1.0 小时 · 铜 100 / 200 单位 · 1085°C · 刚化开，再热 99°C 才来得及倒 · 太烫了，副手拿木钳再夹",
            ),
            (
                forge(true, 60, Some(full), 1184),
                "炭还能烧 1.0 小时 · 铜 100 / 200 单位 · 1184°C · 化开了，用木钳夹出来 · 太烫了，副手拿木钳再夹",
            ),
            (
                Aim::Pit {
                    pos,
                    kind: Hearth::Forge,
                    lit: true,
                    replica: Some(weak),
                },
                "炭还能烧 1.0 小时 · 铜 100 / 200 单位 · 1100°C · 这种燃料最多 1100°C，要更热就换木炭 · 太烫了，副手拿木钳再夹",
            ),
            (
                forge(false, 0, Some(ingots), 45),
                "加木炭或煤，再点火 · 铜锭 ×2 · 45°C",
            ),
        ] {
            assert_eq!(shop.read(aim), format!("锻炉 · {expected}"));
        }
        let tongs = shop.item("wooden-tongs");
        let world = shop.0.0.world_mut();
        let mut own = world.resource_mut::<ClientInventory>();
        own.inventory.offhand =
            Some(ItemStack::builder().item(tongs).count(1).build());
        own.inventory.hotbar[0] = Some(empty);
        assert!(own.inventory.held(HeldSlot::Hotbar(0)).is_some());
        own.inventory.selected = 0;
        let glowing = shop.read(forge(true, 60, Some(ingots), 1000));
        assert!(
            glowing.ends_with("1000°C · 烧红了，用木钳夹出来"),
            "{glowing}"
        );
        for (kind, name) in [(Hearth::Pit, "火塘"), (Hearth::Oven, "烤炉")]
        {
            let pit = FirePit::builder().pos(pos).fuel_minutes(9).build();
            let aim = Aim::Pit {
                pos,
                kind,
                lit: true,
                replica: Some(pit),
            };
            let world = shop.0.0.world();
            let fire = world.resource::<ClientContent>().0.fire.unwrap();
            let degrees = fire.def(kind).unwrap().degrees;
            let expected =
                format!("{name} · 柴火只有 {degrees}°C，铜要 1084°C 才化");
            assert_eq!(shop.read(aim), expected);
        }
    }

    /// Iron over still coals gets no hotter by waiting, which the label tells. Other metal is
    /// hot enough as it is.
    #[test]
    fn still_coals_ask_for_bellows() {
        let mut shop = Workshop::new();
        let pos = Workshop::AT;
        let embers = shop.embers("charcoal");
        let mut read = |code: &str, degrees, blown| {
            let ingot = ItemStack::builder().item(shop.item(code)).count(1);
            let forge = ForgeWork::builder()
                .work(Some(ingot.build()))
                .degrees(degrees)
                .embers(embers)
                .blown(blown)
                .build();
            let pit = FirePit::builder().pos(pos).fuel_minutes(60);
            shop.read(Aim::Pit {
                pos,
                kind: Hearth::Forge,
                lit: true,
                replica: Some(pit.forge(Some(forge)).build()),
            })
        };
        let rest = "750°C 就是余火的头，压风箱才更热";
        assert!(read("iron-ingot", 750, false).contains(rest));
        assert!(!read("iron-ingot", 600, false).contains(rest));
        let blown = read("iron-ingot", 1100, true);
        assert!(blown.contains("正在鼓风 · 烧红了"), "{blown}");
        assert!(read("copper-ingot", 750, false).contains("烧红了"));
        // What the wind has heated stays hot, and asks for nothing but tongs.
        let kept = read("iron-ingot", 1230, false);
        assert!(!kept.contains(rest) && kept.contains("烧红了"), "{kept}");
    }

    /// A forge tells about the heads in it just what the server knows, whatever the rounded
    /// heat looks like.
    #[test]
    fn forges_tell_when_to_take_a_head() {
        use voxelith_core::{Quality, Temper};
        let mut shop = Workshop::new();
        let pos = Workshop::AT;
        let twice = Temper::builder().hard(2).stress(2).build();
        let head = ItemStack::builder().item(shop.item("steel-axe-head"));
        let head = head.count(1).quality(Quality::Fine(twice)).build();
        let dip = "可以淬火了：对着水或装水的木桶按右键 · 再淬有 15% 会裂";
        let ease = "现在取出来放凉就是回火";
        let easing = "正在回火，放着凉透就好";
        let texts = [dip, ease, easing];
        for (lit, degrees, dips, eases, expected) in [
            (true, 900, true, false, Some(dip)),
            (false, 1050, true, false, Some(dip)),
            (false, 1050, false, false, None),
            (false, 815, false, false, None),
            (true, 700, false, true, Some(ease)),
            (true, 700, false, false, None),
            (false, 600, false, false, None),
            (false, 480, false, true, Some(easing)),
        ] {
            let forge = ForgeWork::builder().work(Some(head)).degrees(degrees);
            let forge = forge.dips(dips).eases(eases).build();
            let pit = FirePit::builder().pos(pos).fuel_minutes(60);
            let text = shop.read(Aim::Pit {
                pos,
                kind: Hearth::Forge,
                lit,
                replica: Some(pit.forge(Some(forge)).build()),
            });
            for it in texts {
                let told = text.contains(it);
                assert_eq!(told, expected == Some(it), "{degrees}: {text}");
            }
        }
    }

    /// A furnace tells what is in there and what it still needs, and in the end that the
    /// blooms are ready.
    #[test]
    fn furnaces_tell_what_they_need() {
        let mut shop = Workshop::new();
        let pos = Workshop::AT;
        let stack = |code: &str, count| {
            Some(
                ItemStack::builder()
                    .item(shop.item(code))
                    .count(count)
                    .build(),
            )
        };
        let [ore, coal, blooms, bits, weak] = [
            ("iron-nugget", 45),
            ("charcoal", 3),
            ("iron-bloom", 2),
            ("iron-bits", 19),
            ("lignite", 3),
        ]
        .map(|(code, count)| stack(code, count));
        let world = shop.0.0.world();
        let now = world.resource::<ClientClock>().now().total_hours;
        let load = Bloomery::builder().ore(ore).coal(coal);
        let load = load.hours_left(0.).build();
        let ready = Bloomery::builder().blooms(blooms).at(now).build();
        let seven = Bloomery {
            hours_left: 7.,
            ..load
        };
        for (lit, chimney, inside, expected) in [
            (
                false,
                true,
                Bloomery::builder().build(),
                "倒进铁矿粒，再加木炭",
            ),
            (
                false,
                false,
                load,
                "铁粒 45 / 120 · 木炭 3 / 6 · 能出 2 块 · 顶上要先放烟囱",
            ),
            (
                false,
                true,
                load,
                "铁粒 45 / 120 · 木炭 3 / 6 · 能出 2 块 · 用火把或弓钻点火",
            ),
            // What is short is told by its own name, because nothing else goes in with it.
            (
                false,
                true,
                Bloomery::builder().ore(bits).coal(coal).build(),
                "铁碎块 19 / 120 · 木炭 3 / 6 · 再加 1 份铁碎块",
            ),
            (
                false,
                true,
                Bloomery::builder().ore(ore).build(),
                "铁粒 45 / 120 · 再加木炭、黑煤或无烟煤",
            ),
            (
                false,
                true,
                Bloomery::builder().ore(ore).coal(weak).build(),
                "铁粒 45 / 120 · 褐煤 3 / 6 · 这样炼不了，空手右键取回来",
            ),
            (
                false,
                true,
                Bloomery::builder().coal(coal).build(),
                "木炭 3 / 6 · 再倒进铁矿粒",
            ),
            (true, true, seven, "还要烧 7.0 小时 · 能出 2 块"),
            (
                false,
                true,
                seven,
                "铁粒 45 / 120 · 木炭 3 / 6 · 能出 2 块 · 火灭了，再点接着烧",
            ),
            (
                false,
                true,
                ready,
                "铁块 ×2，900°C · 太烫了，副手拿木钳再夹",
            ),
        ] {
            let pit = FirePit::builder()
                .pos(pos)
                .fuel_minutes(if lit { 420 } else { 0 })
                .bloomery(Some(inside))
                .chimney(chimney);
            let text = shop.read(Aim::Pit {
                pos,
                kind: Hearth::Bloomery,
                lit,
                replica: Some(pit.build()),
            });
            assert_eq!(text, format!("块炼炉 · {expected}"));
        }
    }

    /// A furnace for steel names the first thing that it lacks, and later how long it takes. It
    /// is the same from both of its parts.
    #[test]
    fn steel_takes_one_step_after_the_other() {
        use voxelith_core::{MasonryFlaw, Retort, RetortSpot};
        let mut shop = Workshop::new();
        let stack = |code: &str, count| {
            Some(
                ItemStack::builder()
                    .item(shop.item(code))
                    .count(count)
                    .build(),
            )
        };
        let [iron, few, carbon, coal, steel, coke] = [
            ("iron-ingot", 16),
            ("charcoal", 10),
            ("charcoal", 16),
            ("coal", 6),
            ("blister-steel", 16),
            ("coke", 12),
        ]
        .map(|(code, count)| stack(code, count));
        let world = shop.0.0.world();
        let now = world.resource::<ClientClock>().now().total_hours;
        let load = |goods, carbon, sealed, baked| {
            let load = Retort::builder().goods(goods).carbon(carbon);
            load.sealed(sealed).baked(baked).at(now).build()
        };
        let wall = |x, y, z| Some(MasonryFlaw::Wall(IVec3::new(x, y, z)));
        let ajar = Some(MasonryFlaw::Ajar);
        let empty = load(None, None, false, 0.);
        let closed = load(iron, carbon, true, 0.);
        let begun = load(iron, carbon, true, 30.);
        let done = load(steel, None, true, 0.);
        for (lit, minutes, flaw, inside, expected) in [
            // Only the server sees a wall that is too far away.
            (
                true,
                600,
                Some(MasonryFlaw::Unknown),
                begun,
                "铁锭 16 / 16 · 木炭 16 / 16 · 还要闷 3.8 天 · \
                 煤还能烧 10.0 小时 · 热气留不住，时间不算",
            ),
            (
                false,
                0,
                Some(MasonryFlaw::Casket),
                empty,
                "炉排上面还没放石棺",
            ),
            (false, 0, Some(MasonryFlaw::Door), empty, "正面还没装炉门"),
            (
                false,
                0,
                wall(1, 2, -1),
                closed,
                "这里缺一块耐火砖墙：顶层，东北角",
            ),
            (
                false,
                0,
                wall(-1, 0, 0),
                closed,
                "这里缺一块耐火砖墙：下层，西边",
            ),
            (
                false,
                0,
                wall(0, 2, 0),
                closed,
                "这里缺一块耐火砖墙：顶层，正中",
            ),
            (
                false,
                0,
                ajar,
                empty,
                "石棺是空的，放铁锭，或者放褐煤、黑煤烧焦炭",
            ),
            (
                false,
                0,
                ajar,
                load(iron, few, false, 0.),
                "铁锭 16 / 16 · 木炭 10 / 16 · 还差 6 份木炭或焦炭",
            ),
            (
                false,
                0,
                ajar,
                load(coal, None, false, 0.),
                "黑煤 6 / 16 · 要按 4 块一批放",
            ),
            (
                false,
                0,
                ajar,
                load(iron, carbon, false, 0.),
                "铁锭 16 / 16 · 木炭 16 / 16 · 封口以后闷 5 天，出 泡钢 ×16 · \
                 石棺还没封口，拿一份耐火黏土对准它按右键",
            ),
            (
                false,
                0,
                ajar,
                closed,
                "铁锭 16 / 16 · 木炭 16 / 16 · 封口以后闷 5 天，出 泡钢 ×16 · \
                 打开门，往炉排上放煤",
            ),
            (
                false,
                600,
                ajar,
                closed,
                "铁锭 16 / 16 · 木炭 16 / 16 · 封口以后闷 5 天，出 泡钢 ×16 · \
                 煤还能烧 10.0 小时 · 点火，再关上门",
            ),
            (
                true,
                600,
                None,
                begun,
                "铁锭 16 / 16 · 木炭 16 / 16 · 还要闷 3.8 天 · 煤还能烧 10.0 小时",
            ),
            (
                true,
                600,
                ajar,
                begun,
                "炉门开着，热气都跑了 · 铁锭 16 / 16 · 木炭 16 / 16 · \
                 还要闷 3.8 天 · 煤还能烧 10.0 小时 · 热气留不住，时间不算",
            ),
            (
                false,
                0,
                None,
                begun,
                "铁锭 16 / 16 · 木炭 16 / 16 · 还要闷 3.8 天 · \
                 火灭了，添煤再点接着闷",
            ),
            (
                false,
                0,
                None,
                done,
                "炼好了：泡钢 ×16，950°C · 太烫了，副手拿木钳再夹",
            ),
            (
                false,
                0,
                None,
                load(coke, None, true, 0.),
                "炼好了：焦炭 ×12 · 空手右键取出",
            ),
        ] {
            let inside = Retort {
                whole: flaw.is_none(),
                ..inside
            };
            for (spot, name) in
                [(RetortSpot::Grate, "炉排"), (RetortSpot::Casket, "石棺")]
            {
                let pit = FirePit::builder()
                    .pos(Workshop::AT)
                    .fuel_minutes(minutes)
                    .retort(Some(inside));
                let text = shop.read(Aim::Retort {
                    grate: Workshop::AT,
                    spot,
                    lit,
                    replica: Some(pit.build()),
                    flaw,
                });
                assert_eq!(text, format!("{name} · {expected}"));
            }
        }
    }

    /// Glowing steel in the hand tells whether water is good for it, and how risky that is.
    #[test]
    fn glowing_heads_tell_when_to_dip() {
        use voxelith_core::{Quality, Temper};
        let mut shop = Workshop::new();
        let item = shop.item("steel-axe-head");
        let twice = Temper::builder().hard(2).stress(2).build();
        let once = Temper::builder().tough(1).stress(1).build();
        for (quality, degrees, expected) in [
            (Quality::Forged, 700, "700°C · 不够热，淬不硬，再烧热些"),
            // The text rounds, but what it says about the water does not.
            (Quality::Forged, 814, "810°C · 不够热，淬不硬，再烧热些"),
            (
                Quality::Forged,
                816,
                "810°C · 可以淬火了：对着水或装水的木桶按右键 · 再淬有 5% 会裂",
            ),
            (
                Quality::Forged,
                900,
                "900°C · 可以淬火了：对着水或装水的木桶按右键 · 再淬有 5% 会裂",
            ),
            (
                Quality::Fine(twice),
                900,
                "900°C · 可以淬火了：对着水或装水的木桶按右键 · 再淬有 15% 会裂",
            ),
            (Quality::Forged, 1150, "1150°C · 太热了，等它凉一凉再淬"),
            (Quality::Fine(once), 650, "650°C · 正在回火，放着凉透就好"),
        ] {
            let world = shop.0.0.world_mut();
            let now = world.resource::<ClientClock>().now().total_hours;
            let stack = ItemStack::builder().item(item).count(1);
            let stack = stack.quality(quality);
            let stack = stack.hot(Some(Hot::new(degrees, now))).build();
            let mut bags = world.resource_mut::<ClientInventory>();
            bags.inventory.hotbar[0] = Some(stack);
            // Below shallow water there is soil, which a hoe would work.
            let soil = Aim::Workable {
                pos: Workshop::AT,
                block: BlockId::AIR,
                above: BlockId::AIR.into(),
            };
            for aim in [Aim::Other, soil] {
                let text = shop.read(aim);
                assert_eq!(text, format!("钢斧头 · {expected}"));
            }
        }
    }

    /// No two bricks of a walled kiln share a description, a load that is not all hot enough
    /// tells both numbers, and nobody stokes one that is done.
    #[test]
    fn kilns_tell_every_brick_apart() {
        let mut shop = Workshop::new();
        let hearth = Workshop::AT;
        let mut read = |flaw, heat, chamber| {
            let inside = Dome::builder().heat(heat).build();
            let pit = FirePit::builder().pos(hearth).dome(Some(inside));
            let pit = pit.fuel_minutes(if heat > 0 { 1200 } else { 0 });
            shop.read(Aim::Dome {
                hearth,
                lit: false,
                replica: Some(pit.build()),
                flaw,
                chamber,
            })
        };
        let empty = Chamber::builder().build();
        let mut places = HashSet::new();
        for wall in DomeDef::walls_around(hearth) {
            let step = MasonryFlaw::Wall(wall.0 - hearth.0);
            let text = read(Some(step), 0, empty);
            assert!(places.insert(text.clone()), "{text}");
        }
        for (x, y, z, place) in [
            (1, 0, -2, "下层，北墙靠东"),
            (2, 0, -1, "下层，东墙靠北"),
            (-1, 1, 2, "中层，南墙靠西"),
            (1, 2, 1, "顶层，东南角"),
        ] {
            let wall = MasonryFlaw::Wall(IVec3::new(x, y, z));
            let text = read(Some(wall), 0, empty);
            let expected = format!("蜂窝窑窑膛 · 这里缺一块砖：{place}");
            assert_eq!(text, expected);
        }
        let load = Chamber::builder().ready(3).cool(2).needs(Some(1300));
        assert_eq!(
            read(None, 1200, load.build()),
            "蜂窝窑窑膛 · 1200°C，煤还能烧 20.0 小时 · 3 件还要烧 10 小时 · \
             2 件不够热，至少要 1300°C · 点火，再关上窑门"
        );
        let done = Dome::builder().heat(1300).fired(Some(1300)).build();
        let pit = FirePit::builder().pos(hearth).dome(Some(done));
        let replica = Some(pit.fuel_minutes(0).build());
        for flaw in [None, Some(MasonryFlaw::Unknown)] {
            let text = shop.read(Aim::Dome {
                hearth,
                lit: false,
                replica,
                flaw,
                chamber: Chamber::builder().ready(1).build(),
            });
            let expected = "烧好了，窑都加载、里面没有人挡着就出窑";
            assert_eq!(text, format!("蜂窝窑窑膛 · {expected}"));
        }
    }

    /// A mould counts what is missing, and then the time until its piece is hard.
    #[test]
    fn moulds_count_units_and_hours() {
        let mut shop = Workshop::new();
        let pos = Workshop::AT;
        let block = shop.put(IVec3::ZERO, "mould-axe");
        let metal = shop.item("copper-ingot");
        let aim = Aim::Mould { pos, block };
        let empty = "斧头模具 · 主手拿装着金属液的坩埚，按住右键倒";
        assert_eq!(shop.read(aim), empty);
        let mut pour = |units, degrees, uses| {
            let world = shop.0.0.world_mut();
            let now = world.resource::<ClientClock>().now().total_hours;
            let cast = Cast {
                uses,
                melt: Some(Melt { metal, units }),
                hot: Some(Hot::new(degrees, now)),
            };
            let news = TerrainEvent::Cast(CastChanged { pos, cast });
            world.write_message(news);
            shop.read(aim)
        };
        assert_eq!(
            pour(35, 1100, 5),
            "斧头模具 · 铜 35 / 100 单位 · 还差 65 单位"
        );
        let hot = pour(100, 1100, 3);
        let start = "斧头模具 · 铜 100 / 100 单位 · 1100°C · 液态 · 还要冷 ";
        assert!(hot.starts_with(start), "{hot}");
        assert!(hot.ends_with(" 小时 · 还能浇 3 次"), "{hot}");
        assert!(pour(100, 900, 5).contains("还软"));
        // This would be 900 to the nearest ten, and the metal is not that hot any more.
        assert!(pour(100, 897, 5).contains("890°C"));
        assert_eq!(
            pour(100, 100, 5),
            "斧头模具 · 铜 100 / 100 单位 · 硬了，空着手取出"
        );
    }
}
