//! Lay metal on an anvil, take it off, and hit it with a hammer.
use voxelith_core::{
    AnvilAction, AnvilStop, AnvilView, BlockId, BlockPos, HammerBlow,
    ItemStack, Ray, Smithing, ToolKind, UseAction, Workpiece,
};
use voxelith_protocol::{CraftAction, PlayerPose};

use super::{
    Aim, Interaction,
    blanks::Stroke,
    click::{RightClick, Verdict},
};

impl Interaction<'_, '_> {
    /// Look at the anvil under the crosshair by the rules that the server shares.
    pub(super) fn aimed_anvil(&self) -> Option<(BlockPos, AnvilView<'_>)> {
        let Aim::Anvil { pos, block, stack } = *self.target.aim else {
            return None;
        };
        Some((pos, self.target.content.0.anvil(block, stack)?))
    }

    /// Look at the metal under the crosshair, even if this anvil is too soft for it.
    pub(super) fn aimed_metal(&self) -> Option<(BlockPos, Workpiece<'_>)> {
        let Aim::Anvil { pos, stack, .. } = *self.target.aim else {
            return None;
        };
        Some((pos, self.target.content.0.workpiece(&stack?)?))
    }

    /// Find the blow of the hammer along this ray, if the server would let it through.
    pub(super) fn aimed_blow(
        &self,
        ray: &Ray,
        pose: &PlayerPose,
    ) -> Option<Stroke> {
        let (pos, anvil) = self.aimed_anvil()?;
        let hours = self.target.clock.now().total_hours;
        let work = anvil.struck_by(&self.player.inventory, hours);
        let (_, shape, billet) = work.ok()?;
        let face = anvil.face;
        let blow = HammerBlow {
            at: billet.bar.aimed(face, ray, pos)?,
            mode: self.hammering.mode,
            way: self.hammering.way(pose.yaw),
        };
        let after = shape.strike(billet.bar, blow)?;
        Some(Stroke {
            action: CraftAction::Strike(blow),
            bounds: Smithing::stroke(face, blow, &billet.bar, &after)?,
        })
    }

    /// Repair what is in the main hand on an empty anvil. Anything else can go beside it as a
    /// block, and a spear that is as good as new still flies.
    fn mend(&self, pos: BlockPos, tier: u8, worn: ItemStack) -> Verdict {
        let content = &self.target.content.0;
        let bags = &self.player.inventory;
        let def = content.items.def(worn.item);
        if def.is_none_or(|def| worn.durability >= worn.lasts(def)) {
            return Verdict::Pass;
        }
        match bags.mending((tier, false), content) {
            None => Verdict::Pass,
            Some(Ok(_)) => {
                let mend = bags.offhand.map(|hammer| {
                    let hammer = hammer.item;
                    let mend = UseAction::Mend { pos, worn, hammer };
                    RightClick::Hold(bags.main_hand(), mend)
                });
                mend.into()
            },
            Some(Err(stop)) => Verdict::Stop(Some(stop.key())),
        }
    }

    /// Go on to the next way to use the tool in the main hand, and name it wherever nothing
    /// else does.
    pub(super) fn switch_mode(&mut self) {
        let items = &self.target.content.0.items;
        let bags = &self.player.inventory;
        let held = bags.held(bags.main_hand());
        let tool = held.and_then(|stack| stack.usable_tool(items));
        match tool {
            Some(ToolKind::Hammer) => {
                // The label names the way to hit only for what this hammer can work on.
                let told = self
                    .aimed_anvil()
                    .is_some_and(|(_, anvil)| anvil.in_work(bags).is_ok());
                self.hammering.mode = self.hammering.mode.next();
                if !told {
                    self.notice.say(self.hammering.key());
                }
            },
            // The panel of the pick shows the new use.
            Some(ToolKind::Prospector) => {
                if !self.prospecting.switch() {
                    self.notice.say("prospect.no_nodes");
                }
            },
            _ => {},
        }
    }

    /// Settle a click on an anvil by what the main hand holds. The other one is for tongs.
    pub(super) fn use_anvil(
        &self,
        pos: BlockPos,
        block: BlockId,
        metal: Option<ItemStack>,
    ) -> Verdict {
        let content = &self.target.content.0;
        let bags = &self.player.inventory;
        let main = bags.main_hand();
        let hours = self.target.clock.now().total_hours;
        let Some(anvil) = content.anvil(block, metal) else {
            return Verdict::Pass;
        };
        match (anvil.used_by(bags, hours), bags.held(main)) {
            // The shapes are there as soon as the metal is.
            (Some(Ok(AnvilAction::Lay(piece))), _) if piece.is_open() => {
                Verdict::Act(RightClick::Forge(self.request(pos, main)))
            },
            (Some(Ok(_)), _) => Verdict::Act(self.interact(pos, main)),
            (Some(Err(AnvilStop::Taken)), Some(held)) => {
                let hammer = held.usable_tool(&content.items);
                match anvil.piece() {
                    Ok(piece) if piece.is_open() => {
                        Verdict::Act(RightClick::Open(pos))
                    },
                    Ok(_) if hammer == Some(ToolKind::Hammer) => {
                        Verdict::Act(RightClick::Turn)
                    },
                    Ok(_) => Verdict::Stop(None),
                    Err(stop) => Verdict::Stop(Some(stop.key())),
                }
            },
            (Some(Err(stop)), _) => Verdict::Stop(Some(stop.key())),
            (None, Some(held)) => self.mend(pos, anvil.tier, *held),
            (None, None) => Verdict::Pass,
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::{ecs::system::SystemState, math::DVec3, prelude::*};
    use voxelith_core::{
        Bar, Billet, Face, Facing, HammerMode, HeldSlot, Load, RayHit,
    };
    use voxelith_protocol::{Craft, Interact};

    use super::*;
    use crate::{
        chunks::TerrainQuery,
        hud::Notice,
        input::Action,
        interaction::{Interaction, MiningProgress, UseProgress},
        prospecting::Prospecting,
        smithing::Hammering,
        tests::Harness,
        ui::OpenScreen,
    };

    /// Something that one click at the anvil has done.
    #[derive(Debug, PartialEq)]
    enum Effect {
        /// The server was asked to lay something down or to give it back.
        Moved,
        /// The shapes were offered.
        Offered,
        /// The pushes point another way.
        Turned,
        /// The reason that was given instead.
        Said(&'static str),
    }

    impl Harness {
        /// Prepare what a real pointer would, and hold these things.
        fn at_the_anvil(&mut self, main: Option<ItemStack>, tongs: bool) {
            let tongs = tongs.then(|| self.stack_of("wooden-tongs"));
            let mut player = self.player();
            player.inventory.hotbar[0] = main;
            player.inventory.offhand = tongs;
            self.0
                .init_resource::<Aim>()
                .init_resource::<MiningProgress>()
                .init_resource::<UseProgress>()
                .init_resource::<Notice>();
        }

        /// Make one new item.
        fn stack_of(&self, code: &str) -> ItemStack {
            let content = &self.0.world().resource::<crate::ClientContent>().0;
            let item = content.items.id(&format!("base:{code}")).unwrap();
            ItemStack::fresh(item, 1, content).unwrap()
        }

        /// Look down at a column of the anvil from the south.
        fn above_the_anvil((x, z): (u8, u8)) -> PlayerPose {
            let at = Self::ANVIL.0.as_dvec3()
                + DVec3::new(
                    (f64::from(x) + 0.5) / 16.,
                    0.75,
                    (f64::from(z) + 4.5) / 16.,
                );
            let eye = at + DVec3::new(0., 1.6, 0.4);
            let mut pose = PlayerPose::builder()
                .position(eye)
                .yaw(0.)
                .pitch(-(1.6_f32 / 0.4).atan())
                .build();
            // The eye is above the feet, whatever the posture.
            pose.position -= pose.eye() - eye;
            pose
        }

        /// Click on the anvil with the right button.
        fn click_anvil(&mut self, action: Action) -> Vec<Effect> {
            let world = self.0.world_mut();
            let mut state = SystemState::<(
                Interaction<'_, '_>,
                TerrainQuery<'_>,
            )>::new(world);
            let before = *world.resource::<Hammering>();
            world.resource_mut::<Notice>().clear();
            let (mut input, terrain) = state.get_mut(world).unwrap();
            let hit = Some(RayHit {
                pos: Self::ANVIL,
                face: Face::Up,
            });
            let pose = Self::above_the_anvil((8, 4));
            input.target.update(hit, &terrain);
            input.right_click(hit, &pose, &terrain, action, None);
            let mut asked = world.resource_mut::<Messages<Interact>>();
            let asked: Vec<_> = asked.drain().collect();
            assert!(asked.iter().all(|it| it.slot == HeldSlot::Hotbar(0)));
            let mut offers = world.resource_mut::<Messages<OpenScreen>>();
            let offers: Vec<_> = offers.drain().collect();
            assert!(offers.iter().all(|it| it.0 == Self::ANVIL));
            let turned = *world.resource::<Hammering>() != before;
            let said = world.resource::<Notice>().key();
            [
                (!asked.is_empty()).then_some(Effect::Moved),
                (!offers.is_empty()).then_some(Effect::Offered),
                turned.then_some(Effect::Turned),
                said.map(Effect::Said),
            ]
            .into_iter()
            .flatten()
            .collect()
        }

        /// Find the blow at a column of the anvil.
        fn blow_at(&mut self, at: (u8, u8)) -> Option<Stroke> {
            let world = self.0.world_mut();
            let mut state = SystemState::<(
                Interaction<'_, '_>,
                TerrainQuery<'_>,
            )>::new(world);
            let (mut input, terrain) = state.get_mut(world).unwrap();
            let pose = Self::above_the_anvil(at);
            let sight = pose.ray(pose.look());
            let hit = sight.cast(|pos, out| terrain.selection_boxes(pos, out));
            input.target.update(hit, &terrain);
            input.aimed_blow(&sight, &pose)
        }
    }

    /// One click lays metal down, offers its shapes, turns the pushes or takes it back, and a
    /// refusal tells what is missing.
    #[test]
    fn clicks_depend_on_the_hands_and_the_metal() {
        let mut session = Harness::smithy();
        let hot = session.metal(1000, None);
        let cold = session.metal(20, None);
        let whole = session.metal(1000, Some("copper-saw-blade"));
        let Some(Load::Billet(billet)) = whole.load else {
            unreachable!("a chosen shape");
        };
        let (row, empty) = (0x0fe0, [0; Bar::ROWS]);
        let ground = [0, 0, 0, row, row, row, 0, 0];
        let above = [0, 0, 0, 0, row, row, 0, 0];
        let bar = Bar::stacked([ground, above, empty]).unwrap();
        let begun = ItemStack {
            load: Some(Load::Billet(Billet {
                bar,
                split: 7,
                struck: true,
                ..billet
            })),
            ..whole
        };
        let hammer = Some(session.stack_of("copper-hammer"));
        let stick = Some(session.stack_of("stick"));
        let bare = || vec![Effect::Said("anvil.tongs")];
        let (moved, offered) =
            (|| vec![Effect::Moved], || vec![Effect::Offered]);
        let forged = || vec![Effect::Moved, Effect::Offered];
        let turned = || vec![Effect::Turned];
        for (on_anvil, main, tongs, expected) in [
            // An empty anvil takes metal and nothing else.
            (None, Some(hot), true, forged()),
            (None, Some(hot), false, bare()),
            (None, Some(cold), false, forged()),
            (None, Some(begun), true, moved()),
            (None, stick, true, Vec::new()),
            (None, None, true, Vec::new()),
            // An empty hand takes it off again.
            (Some(hot), None, true, moved()),
            (Some(hot), None, false, bare()),
            (Some(cold), None, false, moved()),
            // Anything in the hand asks for the shapes until the first blow.
            (Some(hot), hammer, true, offered()),
            (Some(whole), hammer, false, offered()),
            (Some(whole), stick, false, offered()),
            (Some(begun), hammer, true, turned()),
            (Some(begun), stick, true, Vec::new()),
            (Some(begun), Some(hot), true, Vec::new()),
        ] {
            session.lay(on_anvil);
            session.at_the_anvil(main, tongs);
            let effects = session.click_anvil(Action::Use);
            assert_eq!(effects, expected, "{on_anvil:?} {main:?} {tongs}");
        }
        // Shift-use leaves the anvil alone.
        session.lay(Some(hot));
        session.at_the_anvil(None, true);
        assert_eq!(session.click_anvil(Action::UseItem), Vec::new());
    }

    /// The crosshair finds a blow only where the server would accept one.
    #[test]
    fn blows_need_heat_a_hammer_and_something_to_do() {
        let mut session = Harness::smithy();
        let saw = session.metal(1000, Some("copper-saw-blade"));
        let hammer = Some(session.stack_of("copper-hammer"));
        session.lay(Some(saw));
        session.at_the_anvil(hammer, false);
        let blow = |mode, at| {
            CraftAction::Strike(HammerBlow {
                at,
                mode,
                way: Facing::North,
            })
        };
        let found = session.blow_at((8, 4)).unwrap();
        assert_eq!(found.action, blow(HammerMode::Flatten, (8, 4)));
        // Beside the metal there is nothing to hit.
        assert_eq!(session.blow_at((2, 1)), None);
        let set = |session: &mut Harness, mode| {
            let mut hammering =
                session.0.world_mut().resource_mut::<Hammering>();
            hammering.mode = mode;
        };
        set(&mut session, HammerMode::Split);
        let found = session.blow_at((8, 4)).unwrap();
        assert_eq!(found.action, blow(HammerMode::Split, (8, 4)));
        assert_eq!(found.bounds.min.map(i32::from), [8, 12, 8]);
        for (stack, main) in [
            (session.metal(540, Some("copper-saw-blade")), hammer),
            (session.metal(1000, None), hammer),
            (saw, Some(session.stack_of("stone-hammer"))),
            (saw, None),
        ] {
            session.lay(Some(stack));
            session.at_the_anvil(main, true);
            assert_eq!(session.blow_at((8, 4)), None, "{stack:?} {main:?}");
        }
        session.lay(None);
        session.at_the_anvil(hammer, true);
        assert_eq!(session.blow_at((8, 4)), None);
    }

    /// The key goes round all ways to use a hammer, and does nothing with other tools.
    #[test]
    fn the_key_switches_only_hammers() {
        let mut session = Harness::smithy();
        for (code, modes) in [
            (
                "copper-hammer",
                [HammerMode::Push, HammerMode::Split, HammerMode::Flatten],
            ),
            ("stone-pickaxe", [HammerMode::Flatten; 3]),
        ] {
            let tool = session.stack_of(code);
            session.at_the_anvil(Some(tool), false);
            for mode in modes {
                let world = session.0.world_mut();
                let mut state = SystemState::<Interaction<'_, '_>>::new(world);
                state.get_mut(world).unwrap().switch_mode();
                let hammering = *world.resource::<Hammering>();
                assert_eq!(hammering.mode, mode);
                // Without any metal in sight, only a remark tells about it.
                let said = world.resource::<Notice>().key();
                let expected = Some(hammering.key());
                assert_eq!(said, expected.filter(|_| code == "copper-hammer"));
            }
            session.0.world_mut().resource_mut::<Notice>().clear();
        }
    }

    /// The remark only stays away while the label tells the new mode itself, which it does for
    /// what this hammer can work on, however cold that is.
    #[test]
    fn the_key_never_goes_unanswered() {
        let mut session = Harness::smithy();
        let saw = |degrees| Some((degrees, Some("copper-saw-blade")));
        for (metal, code, quiet) in [
            (saw(1000), "copper-hammer", true),
            (saw(20), "copper-hammer", true),
            (saw(1000), "stone-hammer", false),
            // Nobody has chosen its shape yet.
            (Some((1000, None)), "copper-hammer", false),
            (None, "copper-hammer", false),
        ] {
            let metal = metal.map(|(heat, shape)| session.metal(heat, shape));
            session.lay(metal);
            let hammer = session.stack_of(code);
            session.at_the_anvil(Some(hammer), false);
            // Aim at the anvil without any click on it.
            session.blow_at((8, 4));
            let world = session.0.world_mut();
            world.resource_mut::<Notice>().clear();
            let mut state = SystemState::<Interaction<'_, '_>>::new(world);
            state.get_mut(world).unwrap().switch_mode();
            let mode = world.resource::<Hammering>().key();
            let said = world.resource::<Notice>().key();
            let expected = (!quiet).then_some(mode);
            assert_eq!(said, expected, "{metal:?} {code}");
        }
    }

    /// The same key turns a prospecting pick over, if the world lets it. The work on a block
    /// begins anew then, and the server hears about the new use.
    #[test]
    fn a_key_switches_the_prospecting_pick() {
        use voxelith_core::{BlockId, ChunkPos, ProspectMode};
        use voxelith_protocol::MiningTarget;
        let mut session = Harness::bundled(Some(vec![
            "core:air".into(),
            "base:granite".into(),
        ]));
        session.block(ChunkPos(IVec3::ZERO), BlockId(1));
        session.0.update();
        let world = session.0.world_mut();
        world.init_resource::<Aim>();
        world.init_resource::<MiningProgress>();
        world.init_resource::<UseProgress>();
        let items = &world.resource::<crate::ClientContent>().0.items;
        let item = items.id("base:copper-prospecting-pick").unwrap();
        let pick = ItemStack::builder().item(item).count(1);
        let pick = pick.durability(Some(300)).build();
        world
            .resource_mut::<crate::ClientInventory>()
            .inventory
            .hotbar[0] = Some(pick);
        let pos = Some(BlockPos(IVec3::new(3, 4, 5)));
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        let mut sent = |world: &mut World, switch: bool| {
            let (mut input, terrain) = state.get_mut(world).unwrap();
            if switch {
                input.switch_mode();
            }
            input.mine(pos, &terrain);
            let mut targets = world.resource_mut::<Messages<MiningTarget>>();
            targets.drain().collect::<Vec<_>>()
        };
        let [density, node] = [ProspectMode::Density, ProspectMode::Node]
            .map(|mode| MiningTarget { pos, mode });
        assert_eq!(sent(world, false), [density]);
        assert_eq!(sent(world, false), []);
        assert_eq!(sent(world, true), [node]);
        assert_eq!(sent(world, true), [density]);
        // Without nodes there is nothing to switch, and the player hears why.
        world.insert_resource(Prospecting::builder().nodes(false).build());
        assert_eq!(sent(world, true), []);
        let said = world.resource::<Notice>().key();
        assert_eq!(said, Some("prospect.no_nodes"));
    }

    /// A held key hits at the pace that the server allows, and so do fast clicks.
    #[test]
    fn blows_keep_their_pace() {
        use std::time::Duration;
        let mut session = Harness::smithy();
        let saw = session.metal(1000, Some("copper-saw-blade"));
        let hammer = Some(session.stack_of("copper-hammer"));
        session.lay(Some(saw));
        session.at_the_anvil(hammer, false);
        let stroke = session.blow_at((8, 4));
        assert!(stroke.is_some());
        let world = session.0.world_mut();
        let mut state = SystemState::<Interaction<'_, '_>>::new(world);
        let mut hits = |clicks: bool| {
            let mut count = 0;
            for frame in 0..60 {
                let step = Duration::from_millis(25);
                world.resource_mut::<Time>().advance_by(step);
                let mut input = state.get_mut(world).unwrap();
                assert!(input.craft(stroke, true, clicks || frame == 0));
                let mut sent = world.resource_mut::<Messages<Craft>>();
                count += sent.drain().count();
            }
            count
        };
        // A second and a half has room for five blows, and the first comes at once.
        let held = hits(false);
        assert!((5..=6).contains(&held), "{held}");
        let clicked = hits(true);
        assert!((5..=6).contains(&clicked), "{clicked}");
        // Without the metal, the same hold does not go on into the anvil.
        session.lay(None);
        assert_eq!(session.blow_at((8, 4)), None);
    }
}
