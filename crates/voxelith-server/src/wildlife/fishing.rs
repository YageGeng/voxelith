//! Lines in the water, from the cast to whatever hangs on the hook in the end.
use std::{sync::Arc, time::Duration};

use bevy::{
    ecs::{entity::EntityHashMap, query::QueryItem, system::SystemParam},
    math::DVec3,
    prelude::*,
};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{
    Angling, Bait, BlockPos, BlockShape, Content, Feat, FishSize, GameMode,
    Gear, HeldSlot, ItemId, ItemStack, Plenty,
};
use voxelith_protocol::{
    Angler, Carrying, Hook, LineLanded, LineRequest, Noise, PlayerPose,
};

use super::{
    Voices,
    shoals::{Approach, Shoal, Waters},
};
use crate::{
    DropSpawn, PlayerInventory, PlayerVitals,
    budget::{Request, Requests},
    edits::Reach,
    reports::Reports,
    sleep::Sleep,
    weather::Weather,
};

/// What hangs on a hook while something pulls at it.
#[derive(Clone, Copy)]
enum Catch {
    /// One of the fish that players have seen coming.
    Seen(Entity),
    /// One that nobody has seen before.
    Fish(FishSize),
    Junk(ItemId),
}

/// What a line waits for.
#[derive(Clone, Copy)]
enum Wait {
    /// Nothing minds the hook until it has sunk at this moment.
    Sinking(Duration),
    /// This fish comes, but others take its turn after the second moment.
    Fish(Approach, Duration),
    /// Something unseen bites at this moment, if there is anything left.
    School(Option<Duration>),
    /// It lets go at this moment.
    Bite(Catch, Duration),
}

/// The line of one player, of which clients only see the float and the hook.
#[derive(TypedBuilder)]
struct Line {
    /// It hangs on this very rod in this hand.
    slot: HeldSlot,
    rod: ItemStack,
    /// What still is on the hook.
    #[builder(default)]
    bait: Option<ItemStack>,
    #[builder(default = false)]
    robbed: bool,
    cell: BlockPos,
    float: DVec3,
    /// How many fish were left at the last look.
    #[builder(default = Plenty::None)]
    plenty: Plenty,
    wait: Wait,
    /// What clients know, so that nothing travels twice.
    #[builder(default)]
    last: Option<Angler>,
}

impl Line {
    /// How far below the float the hook hangs, which is still in the same cell.
    const SINKER: f64 = 0.45;

    /// Tell how this line catches fish. Only a rod can have one.
    fn gear<'a>(&self, content: &'a Content) -> Option<&'a Angling> {
        match self.rod.usable_gear(&content.items)? {
            Gear::Rod(rod) => Some(rod),
            _ => None,
        }
    }

    /// Tell how good the hook is at the moment.
    fn bait(&self, rod: &Angling, content: &Content) -> Bait {
        let bait = self.bait.and_then(|it| content.items.def(it.item)?.bait);
        bait.unwrap_or(rod.bare)
    }

    /// Tell where the hook is.
    fn hook(&self) -> DVec3 {
        self.float - DVec3::Y * Self::SINKER
    }

    /// Tell clients what to show, with the thing that pulls at the hook.
    fn shown(&self, bites: Option<ItemId>) -> Angler {
        let hook = match self.bait {
            Some(bait) => Hook::Bait(bait.item),
            None if self.robbed => Hook::Robbed,
            None => Hook::Bare,
        };
        Angler::builder()
            .float(self.float)
            .plenty(self.plenty)
            .hook(hook)
            .bites(bites)
            .build()
    }
}

/// What a line has to tell the clients, if there is anything new: the thing that pulls at it
/// now, or that nothing does.
type News = Option<Option<ItemId>>;

/// The players as their lines see them.
type Fisher<'a> = (
    &'a PlayerPose,
    &'a mut PlayerInventory,
    &'a PlayerVitals,
    &'a Sleep,
    Has<Carrying>,
);

/// Everything that happens between a rod and the fish.
#[derive(SystemParam)]
pub(crate) struct Fishery<'w, 's> {
    commands: Commands<'w, 's>,
    waters: Waters<'w>,
    shoal: Shoal<'w, 's>,
    weather: Weather<'w>,
    voices: Voices<'w, 's>,
    /// Every line in the water. Nobody saves them.
    lines: Local<'s, EntityHashMap<Line>>,
    /// The column of each fish that hangs on a hook in this tick, once for each.
    claims: Local<'s, Vec<IVec2>>,
    reports: Reports<'w>,
    drops: MessageWriter<'w, DropSpawn>,
    landed: MessageWriter<'w, ToClients<LineLanded>>,
}

impl Fishery<'_, '_> {
    /// Fish bite so many times more slowly in water that is almost ice.
    const TORPID: f64 = 2.;
    const COLD: f32 = 4.;

    /// Answer the clicks of this tick in their order, and let time pass for every line.
    pub(crate) fn fish(
        mut fishery: Fishery<'_, '_>,
        mut players: Query<'_, '_, Fisher<'_>>,
        mut requests: Requests<'_, '_, LineRequest>,
    ) {
        for Request {
            client,
            player: id,
            message,
        } in requests.read()
        {
            let Ok(fisher) = players.get_mut(id) else {
                continue;
            };
            match *message {
                LineRequest::Cast {
                    yaw,
                    pitch,
                    slot,
                    rod,
                    bait,
                } => {
                    let (_, bags, ..) = &fisher;
                    let bags = &bags.inventory;
                    let items = &fishery.waters.world.content().items;
                    let seen = bags.main_hand() == slot
                        && bags.rod(items) == Some(&rod)
                        && bags.bait(items) == bait;
                    let cast = if seen {
                        fishery.cast(id, fisher, [yaw, pitch])
                    } else {
                        Err("the hands hold something else")
                    };
                    if let Err(reason) = cast {
                        fishery.reports.refuse(id, "cast", None, reason);
                    }
                },
                LineRequest::Reel => {
                    if let Some(item) = fishery.reel(id, fisher) {
                        fishery.landed.write(ToClients {
                            targets: SendTargets::Single(client),
                            message: LineLanded(item),
                        });
                    }
                },
            }
        }
        let mut lines = std::mem::take(&mut *fishery.lines);
        fishery.claims.clear();
        for line in lines.values() {
            if let Wait::Bite(catch, until) = line.wait
                && fishery.waters.clock.elapsed < until
            {
                let column = fishery.home(catch, line);
                fishery.claims.extend(column);
            }
        }
        lines.retain(|&id, line| {
            let holds = players
                .get(id)
                .is_ok_and(|fisher| fishery.holds(line, fisher));
            if holds {
                fishery.watch(id, line);
            } else {
                tracing::debug!("the line of {id} tore");
                fishery.stow(id, line);
            }
            holds
        });
        *fishery.lines = lines;
    }

    /// Throw the float into the water in sight, with one piece of bait from the other hand.
    fn cast(
        &mut self,
        id: Entity,
        (pose, mut player, state, sleep, carries): QueryItem<
            '_,
            '_,
            Fisher<'static>,
        >,
        [yaw, pitch]: [f32; 2],
    ) -> Result<(), &'static str> {
        Reach::free_hand(state, carries)?;
        if sleep.0.is_some() {
            return Err("asleep");
        }
        if self.lines.contains_key(&id) {
            return Err("the line is out");
        }
        let pose = pose.turned(yaw, pitch).ok_or(Reach::BLIND)?;
        let world = &self.waters.world;
        let content = world.content();
        let items = &content.items;
        let rod = *player.inventory.rod(items).ok_or("no rod")?;
        let sight = pose.ray(pose.look());
        let block = |at| world.chunks().block(at);
        let cell = Angling::aim(sight, &content.blocks, block);
        let cell = cell.ok_or("no open water in sight")?;
        let baited = player.inventory.bait(items).is_some();
        let bait = baited.then(|| player.spend(HeldSlot::Offhand, 1)).flatten();
        let surface = f64::from(BlockShape::FLUID_SURFACE);
        let float = cell.0.as_dvec3() + DVec3::new(0.5, surface, 0.5);
        let mut line = Line::builder()
            .slot(player.inventory.main_hand())
            .rod(rod)
            .bait(bait)
            .cell(cell)
            .float(float)
            .wait(Wait::Sinking(self.waters.clock.elapsed + Angling::SINKING))
            .build();
        self.count(&mut line);
        tracing::debug!("{id} fishes at {cell:?}: {:?}", line.plenty);
        self.voices.noise(Noise::LineCast, float);
        let shown = line.shown(None);
        line.last = Some(shown);
        self.commands.entity(id).insert(shown);
        self.lines.insert(id, line);
        Ok(())
    }

    /// Pull the line in, and return what has come out of the water with it. Nothing happens
    /// for somebody without one.
    fn reel(
        &mut self,
        id: Entity,
        fisher: QueryItem<'_, '_, Fisher<'static>>,
    ) -> Option<ItemId> {
        let mut line = self.lines.remove(&id)?;
        let (pose, mut player, state, sleep, carries) = fisher;
        let now = self.waters.clock.elapsed;
        if !self.holds(&line, (pose, &player, state, sleep, carries)) {
            self.stow(id, &line);
            return None;
        }
        let catch = match line.wait {
            Wait::Bite(catch, until) => {
                let bait = line.bait.take();
                line.robbed |= bait.is_some();
                (now < until).then_some(catch)
            },
            _ => None,
        };
        let content = Arc::clone(self.waters.world.shared());
        let caught = catch.and_then(|it| self.land(it, &line, &content));
        self.stow(id, &line);
        if let Some(item) = caught {
            tracing::debug!("{id} caught {item:?}");
            player.wear(line.slot, &content);
            self.voices.noise(Noise::FishLanded, line.float);
            if let Some(rest) = player.give(item, &content) {
                let drop = DropSpawn::at_feet(pose, rest);
                self.reports.overflow(&mut self.drops, id, drop);
            }
            if !matches!(catch, Some(Catch::Junk(_))) {
                self.reports.did(id, Feat::Fish);
            }
        }
        // Creative players have never paid for it.
        if let Some(bait) = line.bait
            && player.mode == GameMode::Survival
        {
            player.queue_snapshot();
            let offhand = HeldSlot::Offhand;
            let rest = player.inventory.put_back(offhand, bait, &content);
            if let Some(rest) = rest {
                let drop = DropSpawn::at_feet(pose, rest);
                self.reports.overflow(&mut self.drops, id, drop);
            }
        }
        caught
    }

    /// Take a catch out of the water for good, unless somebody else has been faster.
    fn land(
        &mut self,
        catch: Catch,
        line: &Line,
        content: &Content,
    ) -> Option<ItemId> {
        let rod = line.gear(content)?;
        let (size, column) = match catch {
            Catch::Junk(item) => return Some(item),
            Catch::Fish(size) => (size, line.cell.column()),
            Catch::Seen(fish) => {
                let (_, own, _) = self.shoal.fish.get(fish).ok()?;
                let found = (own.size, own.home);
                self.commands.entity(fish).despawn();
                found
            },
        };
        self.waters.take(column).then(|| rod.catch(size))
    }

    /// Tell which column loses a fish once this comes out of the water. Junk costs none.
    fn home(&self, catch: Catch, line: &Line) -> Option<IVec2> {
        match catch {
            Catch::Junk(_) => None,
            Catch::Fish(_) => Some(line.cell.column()),
            Catch::Seen(fish) => Some(self.shoal.fish.get(fish).ok()?.1.home),
        }
    }

    /// Let a fish bite, unless others already have all that are left on their hooks.
    fn claim(&mut self, column: IVec2) -> bool {
        let left = self.waters.school(column).map_or(0, |(it, _)| it.count());
        let taken = self.claims.iter().filter(|&&it| it == column).count();
        let free = taken < left;
        if free {
            self.claims.push(column);
        }
        free
    }

    /// Tell whether a line still hangs together: it is not too long, its float swims, and the
    /// same hand holds the same rod.
    fn holds(
        &self,
        line: &Line,
        (pose, player, state, sleep, carries): (
            &PlayerPose,
            &PlayerInventory,
            &PlayerVitals,
            &Sleep,
            bool,
        ),
    ) -> bool {
        let bags = &player.inventory;
        Reach::free_hand(state, carries).is_ok()
            && sleep.0.is_none()
            && bags.wields(line.slot)
            && bags.held(line.slot) == Some(&line.rod)
            && pose.position.distance(line.float) <= Angling::LENGTH
            && self.waters.world.is_fluid(line.cell)
    }

    /// Take a line out of the water and let go of the fish that minds it.
    fn stow(&mut self, id: Entity, line: &Line) {
        let now = self.waters.clock.elapsed;
        if let Wait::Fish(Approach { fish, .. }, _)
        | Wait::Bite(Catch::Seen(fish), _) = line.wait
            && let Ok((_, mut fish, _)) = self.shoal.fish.get_mut(fish)
        {
            fish.let_go(now);
        }
        // The player can be gone already.
        self.commands.entity(id).try_remove::<Angler>();
    }

    /// Look how many fish are left around a line. Returns how many times longer than in full
    /// water a bite takes, unless nobody is there.
    fn count(&mut self, line: &mut Line) -> Option<f64> {
        let school = self.waters.school(line.cell.column());
        line.plenty = school.map_or(Plenty::None, |(it, room)| it.plenty(room));
        school.and_then(|(it, room)| it.patience(room))
    }

    /// Tell how many times longer than usual the weather makes a bite take.
    fn torpor(&self, water: BlockPos) -> f64 {
        let weather = self.weather.now(water);
        let cold = weather.is_some_and(|it| it.temperature < Self::COLD);
        if cold { Self::TORPID } else { 1. }
    }

    /// Draw the moment in which something unseen bites, if there is any fish left.
    fn await_school(&mut self, line: &mut Line, rod: &Angling, bait: &Bait) {
        let patience = self.count(line);
        let next = patience.map(|patience| {
            let luck = 0.5 + self.waters.wildlife.rng.f64();
            let slow = patience * self.torpor(line.cell) * luck;
            let seconds = f64::from(rod.seconds) / f64::from(bait.speed);
            self.waters.clock.elapsed + Duration::from_secs_f64(seconds * slow)
        });
        line.wait = Wait::School(next);
    }

    /// Let time pass for a line that still hangs together.
    fn watch(&mut self, id: Entity, line: &mut Line) {
        let now = self.waters.clock.elapsed;
        let content = Arc::clone(self.waters.world.shared());
        let Some(rod) = line.gear(&content) else {
            return;
        };
        let bait = line.bait(rod, &content);
        let news = match line.wait {
            Wait::Sinking(until) if now >= until => {
                self.attract(line, rod, &bait)
            },
            Wait::Fish(coming, until) => {
                self.approach(line, (rod, &bait), (coming, until))
            },
            Wait::School(Some(next)) if now >= next => {
                Some(self.nibble(line, rod, &bait))
            },
            Wait::Bite(catch, until) if now >= until => {
                self.escape(line, catch);
                Some(None)
            },
            _ => None,
        };
        let Some(bites) = news else {
            return;
        };
        if bites.is_some() {
            self.voices.noise(Noise::FishBite, line.float);
        }
        let shown = line.shown(bites);
        if line.last != Some(shown) {
            line.last = Some(shown);
            self.commands.entity(id).insert(shown);
        }
    }

    /// Call one of the fish in sight to a hook that has sunk, or wait for an unseen one.
    fn attract(&mut self, line: &mut Line, rod: &Angling, bait: &Bait) -> News {
        let mut rng = self.waters.wildlife.rng.fork();
        let coming = self.shoal.lure(&self.waters, line.hook(), bait, &mut rng);
        if let Some(coming) = coming {
            let until = self.waters.clock.elapsed + Angling::APPROACH;
            line.wait = Wait::Fish(coming, until);
            return None;
        }
        self.await_school(line, rod, bait);
        Some(None)
    }

    /// Follow the fish that comes until it bites, or until others take its turn.
    fn approach(
        &mut self,
        line: &mut Line,
        (rod, bait): (&Angling, &Bait),
        (coming, until): (Approach, Duration),
    ) -> News {
        let now = self.waters.clock.elapsed;
        let fish = self.shoal.fish.get(coming.fish);
        let fish = fish.map(|(_, it, way)| (it.size, it.home, *way));
        if let Ok((size, home, way)) = fish
            && coming.arrives.is_some_and(|it| now >= it)
        {
            // Somebody can have built a wall since it set out, and then it would come out on
            // the other side. Another one shows itself soon.
            if !self.waters.is_open(way.from, way.to) {
                self.commands.entity(coming.fish).despawn();
                self.await_school(line, rod, bait);
                return Some(None);
            }
            if self.claim(home) {
                let bite = Catch::Seen(coming.fish);
                line.wait = Wait::Bite(bite, now + Angling::BITE);
                return Some(Some(rod.catch(size)));
            }
        } else if fish.is_ok() && now < until {
            return None;
        }
        if let Ok((_, mut fish, _)) = self.shoal.fish.get_mut(coming.fish) {
            fish.let_go(now);
        }
        self.await_school(line, rod, bait);
        Some(None)
    }

    /// Let something unseen bite. Somebody else can have caught the last one meanwhile, or is
    /// about to.
    fn nibble(
        &mut self,
        line: &mut Line,
        rod: &Angling,
        bait: &Bait,
    ) -> Option<ItemId> {
        if self.count(line).is_none() {
            line.wait = Wait::School(None);
            return None;
        }
        let rng = &mut *self.waters.wildlife.rng;
        let (bite, item) = if let Some(junk) = rod.junk.draw(rng) {
            (Catch::Junk(junk), junk)
        } else if self.claim(line.cell.column()) {
            let size = Angling::draw(bait, &mut self.waters.wildlife.rng);
            (Catch::Fish(size), rod.catch(size))
        } else {
            self.await_school(line, rod, bait);
            return None;
        };
        let until = self.waters.clock.elapsed + Angling::BITE;
        line.wait = Wait::Bite(bite, until);
        Some(item)
    }

    /// Let whatever has bitten get away with the bait, after which another one may come.
    fn escape(&mut self, line: &mut Line, catch: Catch) {
        let now = self.waters.clock.elapsed;
        if let Catch::Seen(fish) = catch
            && let Ok((_, mut fish, _)) = self.shoal.fish.get_mut(fish)
        {
            fish.flee(now);
        }
        line.robbed |= line.bait.take().is_some();
        line.wait = Wait::Sinking(now + Angling::SINKING);
    }
}
