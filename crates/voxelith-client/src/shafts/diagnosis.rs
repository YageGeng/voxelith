//! Find out what holds a network up, for the page of the handbook about it.
use bevy::{
    math::{DVec3, Vec3Swizzles},
    platform::collections::HashSet,
    prelude::*,
};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, Content, ItemId, PartKind, Trouble, WaterFlaw,
};
use voxelith_protocol::{EngineState, Noise};

use super::{Drivetrain, Shafts};
use crate::{
    Motion,
    i18n::{Lang, Words},
    interaction::Aim,
};

/// One thing about a network that somebody should know, the most urgent ones first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Finding {
    /// Nothing turns, and this is why.
    Held(Trouble),
    /// Something has broken, and nobody has mended it.
    Broken {
        pos: BlockPos,
        block: BlockId,
        noise: Noise,
    },
    /// This part bears more than it stands, in percent of that.
    Strain(BlockPos, BlockId, u8),
    /// The chain on this pulley bears more than it stands, in percent of that.
    Taut(BlockPos, u8),
    /// Something too far away to be seen bears more than it stands.
    Weak(BlockPos),
    /// The sails here have more wind than they stand.
    Storm(BlockPos),
    /// The strap on this pulley slips.
    Slip(BlockPos),
    /// This machine gets this speed and needs that one.
    Slow {
        pos: BlockPos,
        block: BlockId,
        rpm: f32,
        least: f32,
    },
    /// This machine is too much for the mills.
    Heavy(BlockPos, BlockId),
    /// Water gives nothing to this wheel, or less than it could.
    Water(BlockPos, WaterFlaw),
    /// So many parts need some care. This one is the first of them.
    Worn(BlockPos, BlockId, usize),
    /// No sails turn it, or no wind turns the sails.
    Calm,
    /// No machine has anything to do.
    Idle,
    /// Everything holds. This part bears the most.
    Fine(BlockPos, BlockId, u8),
    /// The same if that is the strap on a pulley.
    FineStrap(BlockPos, ItemId, u8),
}

/// What there is to say about the network that the player has looked at last.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub(crate) struct Diagnosis {
    /// Nothing if nobody has built anything nearby.
    pub(crate) state: Option<NetworkState>,
    pub(crate) findings: Vec<Finding>,
    /// From where the player reads it.
    eye: DVec3,
}

/// The numbers of a whole network, as far as this client sees it.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
pub(crate) struct NetworkState {
    #[builder(default)]
    pub(crate) parts: usize,
    /// The speed of its first part.
    #[builder(default)]
    pub(crate) rpm: f32,
    /// The most that the present wind could give, and what all machines with work would take
    /// at their rated speed, in kW and for the whole network.
    #[builder(default)]
    pub(crate) gives: f32,
    #[builder(default)]
    pub(crate) takes: f32,
}

impl Finding {
    /// Tell whether somebody should do something about it. Nobody has to give work to a machine
    /// or wait for the wind.
    fn is_trouble(&self) -> bool {
        !matches!(
            self,
            Self::Calm
                | Self::Water(..)
                | Self::Worn(..)
                | Self::Idle
                | Self::Fine(..)
                | Self::FineStrap(..)
        )
    }
}

impl Shafts {
    /// Keep in mind which part the crosshair is on, because the handbook covers it.
    pub(super) fn watch(mut shafts: ResMut<'_, Self>, aim: Res<'_, Aim>) {
        let aimed = match *aim {
            Aim::Station { pos, .. }
            | Aim::Container { pos, .. }
            | Aim::Fixture(pos)
            | Aim::Lever(pos)
            | Aim::Pulley(pos)
            | Aim::Shaft(pos) => Some(pos),
            _ => None,
        };
        let aimed = aimed.filter(|it| shafts.places.contains_key(it));
        if shafts.looking != aimed.is_some() {
            shafts.looking = aimed.is_some();
        }
        if aimed.is_some() && shafts.last_seen != aimed {
            shafts.last_seen = aimed;
        }
    }
}

impl Drivetrain<'_, '_> {
    /// Find the network that the player means: the one that they have looked at last, or else
    /// the nearest one.
    fn meant(&self, eye: DVec3) -> Option<u32> {
        let places = &self.shafts.places;
        let near = |at: DVec3| {
            let far = |pos: &BlockPos| (pos.0.as_dvec3() + 0.5 - at).length();
            let all = places.iter().map(|(pos, place)| (far(pos), place));
            all.min_by(|a, b| a.0.total_cmp(&b.0)).map(|it| it.1)
        };
        let seen = self.shafts.last_seen;
        let place = seen.and_then(|it| places.get(&it)).or_else(|| {
            // Whatever stood there may have broken since.
            near(seen.map_or(eye, |it| it.0.as_dvec3() + 0.5))
        })?;
        Some(self.replicas.get(place.0).ok()?.0.network)
    }

    /// Tell whether something is wrong with the network of a part, by the same rule as the page
    /// about it.
    pub(crate) fn ails(&self, pos: BlockPos) -> bool {
        let place = self.shafts.places.get(&pos);
        let parts = place.and_then(|it| self.replicas.get(it.0).ok());
        parts.is_some_and(|(parts, _)| {
            let (_, findings) = self.examine(parts.network);
            findings.iter().any(Finding::is_trouble)
        })
    }

    /// Look over a whole network, and list what there is to say about it.
    fn examine(&self, network: u32) -> (NetworkState, Vec<Finding>) {
        let power = &self.content.0.power;
        let mut state = NetworkState::builder().build();
        let mut broken: Vec<_> = self.shafts.broken.iter().rev().collect();
        // Some part of the network that it has broken out of is in this one now.
        broken.retain(|it| {
            it.gone
                && it.news.witnesses().any(|pos| {
                    let place = self.shafts.places.get(pos);
                    let parts =
                        place.and_then(|it| self.replicas.get(it.0).ok());
                    parts.is_some_and(|it| it.0.network == network)
                })
        });
        let (mut slips, mut taut) = (Vec::new(), Vec::new());
        // Both ends of a strap tell the same. One of them can be too far away to be seen.
        let mut seen = HashSet::new();
        let mut is_new = |pos: BlockPos, what: &'static str| {
            let strap = self.strap(pos);
            seen.insert((what, strap.map_or(pos, |it| it.owner(pos))))
        };
        let mut weakest = None;
        let mut machines = Vec::new();
        let (mut water, mut worn) = (Vec::new(), Vec::new());
        let mut belts = HashSet::new();
        let mut trouble = None;
        let mut most: Option<(u8, BlockPos, BlockId)> = None;
        let mut tight: Option<(u8, BlockPos)> = None;
        let own = self.replicas.iter();
        for (parts, pace) in own.filter(|it| it.0.network == network) {
            state.parts += parts.parts.len();
            state.rpm = pace.rpm;
            trouble = trouble.or(pace.trouble);
            (state.gives, state.takes) = (pace.gives, pace.takes);
            for (part, &share) in parts.parts.iter().zip(&pace.strain) {
                if pace.trouble == Some(Trouble::Strain(part.pos)) {
                    weakest = Some((share, part.pos, part.block));
                }
                if most.is_none_or(|it| share > it.0) {
                    most = Some((share, part.pos, part.block));
                }
                let (pos, block) = (part.pos, part.block);
                // Both ends of a worn belt count as one.
                let straps = &self.content.0.straps;
                let belt = part.strap;
                let belt = belt.filter(|it| straps.fresh(it.item).is_some());
                let frays = belt.is_some_and(|it| belts.insert(it.owner(pos)));
                if power.mended(block).is_some() || frays {
                    worn.push((pos, block));
                }
                let mut engines = pace.engines.iter();
                let news = engines.find(|it| it.pos == pos);
                if news.is_some_and(|it| it.state == EngineState::Slow)
                    && let Some(PartKind::Machine(machine)) =
                        power.part(block).map(|it| it.kind)
                {
                    let rpm = pace.rpm * part.turn.abs();
                    let least = machine.least_rpm;
                    machines.push(if machine.runs_at(rpm) {
                        Finding::Heavy(pos, block)
                    } else {
                        Finding::Slow {
                            pos,
                            block,
                            rpm,
                            least,
                        }
                    });
                }
            }
            water.extend(pace.wheels.iter().filter_map(|it| {
                Some(Finding::Water(it.pos, it.site.flaw()?))
            }));
            for it in &pace.links {
                if it.strain > 100 && is_new(it.pos, "taut") {
                    taut.push((it.pos, it.strain));
                }
                if tight.is_none_or(|(most, _)| it.strain > most) {
                    tight = Some((it.strain, it.pos));
                }
            }
            for &pos in &pace.slipping {
                if is_new(pos, "slip") {
                    slips.push(Finding::Slip(pos));
                }
            }
        }
        let held = trouble.filter(|it| it.holds()).map(Finding::Held);
        let mut found = Vec::from_iter(held);
        let broken = broken.into_iter().map(|it| Finding::Broken {
            pos: it.news.pos,
            block: it.news.block,
            noise: it.news.noise,
        });
        if held.is_none() {
            // The server knows what gives way first, which need not bear the most right now, and
            // can lie where nobody sees it.
            let strain =
                |(share, pos, block)| Finding::Strain(pos, block, share);
            let owner = |pos| self.strap(pos).map_or(pos, |it| it.owner(pos));
            let first = match trouble {
                Some(Trouble::Strain(at)) => {
                    Some(weakest.map_or(Finding::Weak(at), strain))
                },
                Some(Trouble::Taut(at)) => {
                    let place = taut.iter().position(|it| owner(it.0) == at);
                    let known = place.map(|it| taut.remove(it));
                    Some(known.map_or(Finding::Weak(at), |(pos, share)| {
                        Finding::Taut(pos, share)
                    }))
                },
                _ => None,
            };
            found.extend(first);
            if weakest.is_none() {
                found.extend(most.filter(|it| it.0 > 100).map(strain));
            }
            let taut = taut.into_iter();
            found.extend(taut.map(|(pos, share)| Finding::Taut(pos, share)));
            if let (true, Some(Trouble::Slip(at))) = (slips.is_empty(), trouble)
            {
                slips.push(Finding::Slip(at));
            }
            if let Some(Trouble::Storm(at)) = trouble {
                found.push(Finding::Storm(at));
            }
            found.extend(slips);
            found.extend(broken);
            // Without any wind it says nothing that the machines stand still, and a gap in the
            // shafts explains both.
            let calm = state.gives <= 0.;
            if !calm {
                found.extend(machines);
                found.extend((state.takes <= 0.).then_some(Finding::Idle));
            } else if found.is_empty() && water.is_empty() {
                found.push(Finding::Calm);
            }
            found.extend(water);
            let count = worn.len();
            let first = worn.first();
            found.extend(
                first.map(|&(pos, block)| Finding::Worn(pos, block, count)),
            );
        } else {
            found.extend(broken);
        }
        if found.is_empty() {
            let part = most.map(|it| (it.0, Finding::Fine(it.1, it.2, it.0)));
            let strap = tight.and_then(|(share, pos)| {
                let item = self.strap(pos)?.item;
                Some((share, Finding::FineStrap(pos, item, share)))
            });
            let both = part.into_iter().chain(strap);
            found.extend(both.max_by_key(|it| it.0).map(|it| it.1));
        }
        found.truncate(Diagnosis::MOST);
        (state, found)
    }
}

impl Diagnosis {
    /// The page has room for so many findings.
    const MOST: usize = 5;
    /// Look at the network that the player means once more.
    pub(crate) fn update(
        mut diagnosis: ResMut<'_, Self>,
        train: Drivetrain<'_, '_>,
        motion: Res<'_, Motion>,
    ) {
        // Every step of the reader would change the words, and nobody walks while they read.
        let eye = motion.pose.eye().floor() + 0.5;
        let network = train.meant(eye);
        let seen = network.map(|it| train.examine(it));
        let (state, findings) = seen.unzip();
        diagnosis.set_if_neq(Self {
            state,
            findings: findings.unwrap_or_default(),
            eye,
        });
    }

    /// Describe a place by the way that leads there.
    fn place(&self, pos: BlockPos, words: Words<'_>) -> String {
        let way = pos.0.as_dvec3() + 0.5 - self.eye;
        let far = way.x.hypot(way.z).round();
        let up = way.y.round();
        let text = if far < 1. {
            words.text("diagnosis.here").to_owned()
        } else {
            let side = words.text(Lang::compass(way.xz())).to_owned();
            let args = [("side", side), ("blocks", far.to_string())];
            words.format("diagnosis.where", &args)
        };
        let key = if up >= 2. {
            "diagnosis.above"
        } else if up <= -2. {
            "diagnosis.below"
        } else {
            return text;
        };
        text + &words.format(key, &[("blocks", up.abs().to_string())])
    }

    /// Write everything down, one line after the other.
    pub(crate) fn lines(
        &self,
        content: &Content,
        words: Words<'_>,
    ) -> Vec<String> {
        let Some(state) = self.state else {
            return vec![words.text("diagnosis.none").to_owned()];
        };
        let number = |it: f32| format!("{it:.1}");
        // A breath of wind is not the same as none.
        let faint = state.gives > 0. && state.gives < 0.05;
        let gives = if faint {
            "<0.1".to_owned()
        } else {
            number(state.gives)
        };
        let mut lines = vec![words.format(
            "diagnosis.state",
            &[
                ("parts", state.parts.to_string()),
                ("rpm", number(state.rpm)),
                ("gives", gives),
                ("takes", number(state.takes)),
            ],
        )];
        let name = |block: BlockId| {
            let def = content.blocks.def(block);
            def.map_or("", |def| words.block(def)).to_owned()
        };
        lines.extend(self.findings.iter().map(|finding| {
            let part = |pos, block| {
                let at = self.place(pos, words);
                vec![("part", name(block)), ("at", at)]
            };
            let place = |pos| vec![("at", self.place(pos, words))];
            let (key, args) = match *finding {
                Finding::Held(Trouble::Jam(at)) => ("diagnosis.jam", place(at)),
                Finding::Held(Trouble::Blocked(at)) => {
                    ("diagnosis.blocked", place(at))
                },
                Finding::Held(Trouble::Braked) => {
                    ("diagnosis.braked", Vec::new())
                },
                Finding::Held(_) => ("diagnosis.edge", Vec::new()),
                Finding::Broken { pos, block, noise } => {
                    let kind = content.power.part(block).map(|it| it.kind);
                    match (noise, kind) {
                        (Noise::Chain, _) => ("diagnosis.chain", place(pos)),
                        (Noise::Strip, _) => {
                            ("diagnosis.stripped", part(pos, block))
                        },
                        (_, Some(PartKind::Rotor(_))) => {
                            ("diagnosis.sails", place(pos))
                        },
                        _ => ("diagnosis.broken", part(pos, block)),
                    }
                },
                Finding::Strain(pos, block, share) => {
                    let mut args = part(pos, block);
                    args.push(("share", share.to_string()));
                    ("diagnosis.strain", args)
                },
                Finding::Taut(at, share) => {
                    let mut args = place(at);
                    args.push(("share", share.to_string()));
                    ("diagnosis.taut", args)
                },
                Finding::Weak(at) => ("diagnosis.weak", place(at)),
                Finding::Storm(at) => ("diagnosis.storm", place(at)),
                Finding::Slip(at) => ("diagnosis.slip", place(at)),
                Finding::Slow {
                    pos,
                    block,
                    rpm,
                    least,
                } => {
                    let mut args = part(pos, block);
                    args.push(("rpm", number(rpm)));
                    args.push(("least", least.to_string()));
                    ("diagnosis.slow", args)
                },
                Finding::Heavy(pos, block) => {
                    ("diagnosis.heavy", part(pos, block))
                },
                Finding::Water(at, flaw) => {
                    let mut args = place(at);
                    let why = words.text(flaw.reason()).to_owned();
                    args.push(("why", why));
                    ("diagnosis.water", args)
                },
                Finding::Worn(pos, block, count) => {
                    let mut args = part(pos, block);
                    args.push(("count", count.to_string()));
                    ("diagnosis.worn", args)
                },
                Finding::Calm => ("diagnosis.calm", Vec::new()),
                Finding::Idle => ("diagnosis.idle", Vec::new()),
                Finding::Fine(pos, block, share) => {
                    let mut args = part(pos, block);
                    args.push(("share", share.to_string()));
                    ("diagnosis.fine", args)
                },
                Finding::FineStrap(pos, item, share) => {
                    let def = content.items.def(item);
                    let name = def.map_or("", |it| words.item(it)).to_owned();
                    let mut args = place(pos);
                    args.push(("part", name));
                    args.push(("share", share.to_string()));
                    ("diagnosis.fine", args)
                },
            };
            words.format(key, &args)
        }));
        lines
    }
}
