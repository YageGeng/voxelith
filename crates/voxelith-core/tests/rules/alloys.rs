//! Mix metals in a crucible, and see what comes out.
use voxelith_core::{
    Blend, Casting, Content, Firmness, Forge, ForgeAction, ForgeStop, Hot,
    ItemId, ItemStack, Load, Melt, PourStop,
};

use super::Shipped;

/// The shipped pack with short names for the metals.
struct Foundry(Content);

impl Foundry {
    /// Share the pack that every test uses.
    fn load() -> Self {
        Self(Shipped::content())
    }

    /// Find an item of the pack.
    fn item(&self, code: &str) -> ItemId {
        self.0.items.id(&format!("base:{code}")).expect(code)
    }

    /// Put so many units of each metal into a crucible.
    fn blend(&self, parts: &[(&str, u16)]) -> Blend<ItemId> {
        let melts = parts.iter().map(|&(metal, units)| {
            let metal = self.item(&format!("{metal}-ingot"));
            Melt { metal, units }
        });
        melts
            .fold(None, |blend: Option<Blend<_>>, melt| match blend {
                Some(blend) => blend.with(melt),
                None => Some(Blend::from(melt)),
            })
            .expect("a few metals")
    }

    /// Name what a blend becomes, and tell when it flows.
    fn melted(&self, parts: &[(&str, u16)]) -> (&str, u16) {
        let blend = self.blend(parts);
        let molten = self.0.metals.molten(&blend).expect("metal");
        let code = &self.0.items.def(molten.metal.ingot).expect("shipped").code;
        let name = code.strip_prefix("base:").expect("shipped");
        (name.strip_suffix("-ingot").expect("shipped"), molten.melts)
    }

    /// Hold a crucible with these metals at some heat, at the hour one.
    fn crucible(&self, parts: &[(&str, u16)], degrees: u16) -> ItemStack {
        let crucible = ItemStack::fresh(self.item("crucible"), 1, &self.0);
        ItemStack {
            hot: Some(Hot::new(degrees, 1.)),
            load: Some(Load::Melt(self.blend(parts))),
            ..crucible.expect("shipped")
        }
    }

    /// Look up what a mould makes.
    fn casting(&self, shape: &str) -> &Casting {
        let mould = self
            .0
            .blocks
            .id(&format!("base:mould-{shape}"))
            .expect("shipped");
        self.0.castings.get(mould).expect("shipped")
    }
}

/// Each bronze has its own shares, up to and with both limits. Everything else is poor.
#[test]
fn shares_decide_about_the_bronze() {
    let foundry = Foundry::load();
    for (parts, bronze) in [
        (&[("copper", 180), ("tin", 20)][..], "tin-bronze"),
        (&[("tin", 15), ("copper", 110)], "tin-bronze"),
        (&[("tin", 10), ("copper", 115)], "tin-bronze"),
        (&[("tin", 5), ("copper", 95)], "poor-bronze"),
        (&[("tin", 15), ("copper", 85)], "poor-bronze"),
        (
            &[("zinc", 50), ("bismuth", 30), ("copper", 120)],
            "bismuth-bronze",
        ),
        (
            &[("copper", 100), ("zinc", 60), ("bismuth", 40)],
            "bismuth-bronze",
        ),
        (
            &[("copper", 145), ("zinc", 35), ("bismuth", 20)],
            "poor-bronze",
        ),
        (
            &[("gold", 20), ("silver", 20), ("copper", 160)],
            "black-bronze",
        ),
        (
            &[("gold", 35), ("silver", 20), ("copper", 145)],
            "poor-bronze",
        ),
        // Something of everything, or nothing that belongs together.
        (&[("copper", 180), ("silver", 20)], "poor-bronze"),
        (
            &[("copper", 160), ("tin", 20), ("silver", 10), ("gold", 10)],
            "poor-bronze",
        ),
        (&[("tin", 100), ("zinc", 100)], "poor-bronze"),
    ] {
        assert_eq!(foundry.melted(parts).0, bronze, "{parts:?}");
    }
    for metal in ["copper", "tin", "zinc", "bismuth", "silver", "gold"] {
        assert_eq!(foundry.melted(&[(metal, 45)]).0, metal);
    }
}

/// A new blend needs the heat of its hardest metal. Only once it is bronze it melts sooner.
#[test]
fn bronze_melts_again_with_less_heat() {
    let foundry = Foundry::load();
    let mixed = [("tin", 20), ("copper", 180)];
    assert_eq!(foundry.melted(&mixed), ("tin-bronze", 1084));
    assert_eq!(foundry.melted(&[("tin-bronze", 200)]), ("tin-bronze", 950));
    assert_eq!(foundry.melted(&[("bismuth-bronze", 5)]).1, 850);
    let content = &foundry.0;
    let blend = foundry.blend(&mixed);
    let molten = content.metals.molten(&blend).unwrap();
    for (degrees, firmness) in [
        (1084., Firmness::Liquid),
        (1083., Firmness::Soft),
        (474., Firmness::Hard),
    ] {
        assert_eq!(molten.firmness(degrees), firmness, "{degrees}");
    }
    let casting = foundry.casting("pickaxe");
    let mut cast = casting.fresh();
    let mut cold = foundry.crucible(&mixed, 1000);
    let poured = casting.pour(&mut cast, &mut cold, 1., content);
    assert_eq!(poured, Err(PourStop::Cold));
    // The rest in the crucible has become bronze as well, and still flows at this heat.
    let mut hot = foundry.crucible(&mixed, 1090);
    assert_eq!(casting.pour(&mut cast, &mut hot, 1., content), Ok(100));
    let bronze = foundry.item("tin-bronze-ingot");
    let melt = Melt {
        metal: bronze,
        units: 100,
    };
    assert_eq!(cast.melt, Some(melt));
    assert_eq!(hot.blend(), Some(Blend::from(melt)));
    let head = foundry.item("tin-bronze-pickaxe-head");
    assert_eq!(casting.finished(&cast, 9., content), Ok(head));
    let hammer = foundry.casting("hammer");
    let later = hammer.pour(&mut hammer.fresh(), &mut hot, 1.2, content);
    assert_eq!(later, Ok(100));
    assert_eq!(hot.blend(), None);
}

/// Another metal does not go on top of the first, and a bell is only for copper.
#[test]
fn moulds_tell_the_metals_apart() {
    let foundry = Foundry::load();
    let content = &foundry.0;
    let anvil = foundry.casting("anvil");
    let mut cast = anvil.fresh();
    let pour = |cast: &mut _, casting: &Casting, metal| {
        let mut crucible = foundry.crucible(&[(metal, 200)], 1200);
        casting.pour(cast, &mut crucible, 1., content)
    };
    assert_eq!(pour(&mut cast, anvil, "tin-bronze"), Ok(200));
    for other in ["black-bronze", "copper"] {
        assert_eq!(pour(&mut cast, anvil, other), Err(PourStop::Mixed));
    }
    for _ in 0..4 {
        assert_eq!(pour(&mut cast, anvil, "tin-bronze"), Ok(200));
    }
    let made = anvil.finished(&cast, 9., content);
    assert_eq!(made, Ok(foundry.item("tin-bronze-anvil")));
    let bell = foundry.casting("bell");
    let unfit = pour(&mut bell.fresh(), bell, "tin-bronze");
    assert_eq!(unfit, Err(PourStop::Unfit));
    let ingot = foundry.casting("ingot");
    for metal in ["tin", "gold", "poor-bronze"] {
        assert_eq!(pour(&mut ingot.fresh(), ingot, metal), Ok(100));
        let unfit = pour(&mut anvil.fresh(), anvil, metal);
        assert_eq!(unfit.is_ok(), metal == "poor-bronze", "{metal}");
    }
}

/// Melting bronze again and again never makes tin out of copper, and poor bronze is not lost.
#[test]
fn nobody_stretches_the_tin() {
    let foundry = Foundry::load();
    let content = &foundry.0;
    // Even at the lower limit there is no room for more copper.
    for (bronze, added) in [
        ("tin-bronze", &["tin"][..]),
        ("bismuth-bronze", &["zinc", "bismuth"]),
        ("black-bronze", &["silver", "gold"]),
    ] {
        let whole = [(bronze, 195), ("copper", 5)];
        assert_eq!(foundry.melted(&whole).0, "poor-bronze", "{bronze}");
        let ingot = foundry.item(&format!("{bronze}-ingot"));
        let metal = content.metals.get(ingot).unwrap();
        let blend = foundry.blend(&[(bronze, 100)]);
        let pure = content.metals.pure(&blend);
        assert_eq!(pure.iter().map(|it| it.1).sum::<u32>(), 10_000);
        for metal_code in added {
            let id = foundry.item(&format!("{metal_code}-ingot"));
            let share = pure.iter().find(|it| it.0 == id).unwrap().1;
            let least = metal.alloy.iter().find(|it| it.0 == id).unwrap().1[0];
            assert_eq!(share, u32::from(least) * 100);
        }
    }
    // Two bronzes spoil each other, and poor bronze counts as copper.
    let both = [("tin-bronze", 100), ("black-bronze", 100)];
    assert_eq!(foundry.melted(&both).0, "poor-bronze");
    let saved = [("poor-bronze", 180), ("tin", 20)];
    assert_eq!(foundry.melted(&saved).0, "tin-bronze");
    let more = [("tin-bronze", 100), ("tin", 5), ("copper", 45)];
    assert_eq!(foundry.melted(&more).0, "tin-bronze");
}

/// A cold crucible gives back what went in last, a hot one nothing.
#[test]
fn a_wrong_handful_comes_out_again() {
    let foundry = Foundry::load();
    let content = &foundry.0;
    let mut forge = Forge::builder().at(1.).build();
    forge
        .put(
            ItemStack::fresh(foundry.item("crucible"), 1, content).unwrap(),
            false,
            1.,
        )
        .unwrap();
    for (metal, units) in [("tin", 10), ("copper", 90)] {
        let metal = foundry.item(&format!("{metal}-ingot"));
        forge.fill(Melt { metal, units }, false, 1.).unwrap();
    }
    let nuggets = |code: &str, count| {
        vec![ItemStack::fresh(foundry.item(code), count, content).unwrap()]
    };
    // Whoever may touch it may also reach into it, by the heat that everybody sees.
    for (heat, cold) in [(400., false), (61., false), (60.4, true)] {
        let mut warm = forge;
        warm.heat = heat;
        let view = warm.view(true, 1., content).degrees;
        assert_eq!(f64::from(view) <= Hot::TOUCH, cold, "{heat}");
        assert_eq!(warm.unload(true, 1., content).is_some(), cold, "{heat}");
    }
    // One nugget too many comes out with all of its kind, and the copper stays.
    let tin = foundry.item("tin-ingot");
    let mut spoilt = forge;
    let more = Melt {
        metal: tin,
        units: 5,
    };
    spoilt.fill(more, false, 1.).unwrap();
    let tin = Some(nuggets("tin-nugget", 3));
    assert_eq!(spoilt.unload(false, 1., content), tin);
    let mut undo = || forge.unload(false, 1., content);
    assert_eq!(undo(), Some(nuggets("copper-bits", 18)));
    assert_eq!(undo(), Some(nuggets("tin-nugget", 2)));
    assert_eq!(undo(), None);
    assert_eq!(forge.work.unwrap().load, None);
}

/// Four metals share a crucible at most, and what no hammer moves stays out of the coals.
#[test]
fn a_crucible_has_its_limits() {
    let foundry = Foundry::load();
    let content = &foundry.0;
    let fires = content.fire.unwrap();
    let click = |work: Option<&ItemStack>, code: &str| {
        let held = ItemStack::fresh(foundry.item(code), 9, content).unwrap();
        let mut forge = Forge::builder().at(1.).build();
        forge.work = work.copied();
        let view = forge.view(false, 1., content);
        fires.work_forge(view, Some(&held), true, content)
    };
    let four = [("copper", 50), ("tin", 5), ("zinc", 5), ("gold", 5)];
    let full = foundry.crucible(&four, 20);
    let refused = Some(Err(ForgeStop::Mixed));
    assert_eq!(click(Some(&full), "silver-nugget"), refused);
    let added = Some(Ok(ForgeAction::Fill(9)));
    assert_eq!(click(Some(&full), "tin-nugget"), added);
    assert_eq!(
        click(Some(&full), "tin-ingot"),
        Some(Ok(ForgeAction::Fill(1)))
    );
    assert_eq!(click(None, "tin-ingot"), None);
    let laid = Some(Ok(ForgeAction::Put(4)));
    assert_eq!(click(None, "black-bronze-ingot"), laid);
    let ingot = ItemStack::fresh(foundry.item("gold-ingot"), 1, content);
    assert!(content.workpiece(&ingot.unwrap()).is_none());
}
