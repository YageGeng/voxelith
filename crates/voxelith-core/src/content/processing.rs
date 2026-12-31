//! Read what players make of things at a block, such as a quern or a compost bin.
use std::{sync::Arc, time::Duration};

use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{
    BlockDef, BlockRegistry, Content, ContentError, Ingredient, ItemRegistry,
    RecipeInput,
    def::Remap,
    index::{Book, Entry},
    pack::{Known, PackBook, PackFile},
    recipes::{InputFile, OutputFile, RecipeLoader},
};
use crate::{BlockId, BlockPos, ItemId, ItemStack, Tub, UseAction};

/// What a player does, whichever station of a chain is in front of it. Every step of a
/// chain therefore has the same one, but no other process of this session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessId(u16);

/// One thing that a player can do at a station.
///
/// With an input it takes a while, and the hand goes on as long as it holds enough. An
/// empty hand takes out what is ready with a single click.
#[derive(Debug, Clone, TypedBuilder)]
pub struct Process {
    pub id: ProcessId,
    pub station: BlockId,
    /// The same station in every direction, if players can turn it.
    #[builder(default)]
    looks: Arc<[BlockId]>,
    #[builder(default)]
    pub input: Option<RecipeInput>,
    pub outputs: Vec<(ItemId, u16)>,
    /// The outputs are whatever a hammer makes of the input.
    #[builder(default)]
    pub crushes: bool,
    /// What the other hand has to hold. One batch wears it down once.
    #[builder(default)]
    pub tool: Option<Ingredient>,
    /// What the station turns into. Without it the station stays as it is.
    #[builder(default)]
    pub becomes: Option<BlockId>,
    /// How long one batch takes.
    pub duration: Duration,
    /// Whether nobody gets there through a wall, such as into a nest or a trough.
    #[builder(default)]
    pub exposed: bool,
}

/// Every process in pack and file order. No two of them share a station and an input.
pub type ProcessBook = Book<Process>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProcessFile {
    station: Option<String>,
    /// Several stations in a row, each of which turns into the next one.
    chain: Option<Vec<String>>,
    input: Option<InputFile>,
    #[serde(default)]
    outputs: Vec<OutputFile>,
    #[serde(default)]
    crushes: bool,
    tool: Option<InputFile>,
    becomes: Option<String>,
    // A share of a second has to stay exact, or every batch takes a tick more.
    seconds: Option<f64>,
    #[serde(default)]
    exposed: bool,
}

impl Process {
    /// Tell whether a hand holds enough for one batch. Taking out needs nothing.
    pub fn is_fed_by(&self, held: Option<&ItemStack>) -> bool {
        self.input.is_none_or(|input| {
            held.is_some_and(|stack| stack.count >= input.count)
        })
    }

    /// Tell whether players do this at a block, whichever way it faces.
    pub fn is_at(&self, block: BlockId) -> bool {
        self.station == block || self.looks.contains(&block)
    }

    /// Name what this station turns into, which goes on facing the same way.
    pub fn next(
        &self,
        station: BlockId,
        blocks: &BlockRegistry,
    ) -> Option<BlockId> {
        let becomes = self.becomes?;
        match blocks.def(station)?.facing() {
            Some(facing) => blocks.faced(becomes, facing),
            None => Some(becomes),
        }
    }

    /// Tell whether a machine with this tool, if it has any, can do this by itself: it makes
    /// something out of what goes in, needs no other hand, and leaves its station as it is.
    pub(crate) fn is_automatic(&self, own: Option<Ingredient>) -> bool {
        let equipped = match (self.tool, own) {
            (None, _) => true,
            (
                Some(Ingredient::Tool(kind, tier)),
                Some(Ingredient::Tool(own, reach)),
            ) => kind == own && tier <= reach,
            _ => false,
        };
        self.input.is_some()
            && equipped
            && self.becomes.is_none()
            && (self.crushes || !self.outputs.is_empty())
    }

    /// Name the work of a hand that feeds this kind of item to the station here.
    pub fn hold(&self, pos: BlockPos, item: ItemId) -> UseAction {
        UseAction::Process {
            pos,
            item,
            process: self.id,
            duration: self.duration,
        }
    }

    /// Make one batch, no fresher than what goes into it.
    pub fn products(
        &self,
        source: Option<&ItemStack>,
        content: &Content,
    ) -> Vec<ItemStack> {
        let item = source.map(|stack| stack.item);
        self.made_of(item, &content.items)
            .filter_map(|(item, count)| {
                ItemStack::made_of(item, count, source.into_iter(), content)
            })
            .collect()
    }

    /// List what comes of one batch of this kind of item.
    pub fn made_of(
        &self,
        item: Option<ItemId>,
        items: &ItemRegistry,
    ) -> impl Iterator<Item = (ItemId, u16)> {
        let crushed = item.filter(|_| self.crushes);
        let crushed = crushed.and_then(|item| items.def(item)?.crushes);
        self.outputs.iter().copied().chain(crushed)
    }

    /// Tell whether some liquid comes of it, which only a barrel below the station catches.
    pub fn is_wet(&self, items: &ItemRegistry) -> bool {
        self.outputs.iter().any(|it| items.is_liquid(it.0))
    }

    /// Let everything liquid in one batch run into the barrel below, if there is room for all of
    /// it.
    pub fn runs_into(
        &self,
        mut tub: Tub,
        source: Option<&ItemStack>,
        content: &Content,
    ) -> Option<Tub> {
        let mut wet = self.products(source, content).into_iter();
        wet.all(|it| !content.items.is_liquid(it.item) || tub.pour(it))
            .then_some(tub)
    }

    /// Tell whether nothing liquid in one batch gets lost at a station with this barrel below, or
    /// with none.
    pub fn is_caught(
        &self,
        tub: Option<Tub>,
        source: Option<&ItemStack>,
        content: &Content,
    ) -> bool {
        tub.map_or(!self.is_wet(&content.items), |tub| {
            self.runs_into(tub, source, content).is_some()
        })
    }

    /// Tell whether the other hand holds the tool that the work takes, if any.
    pub fn is_wielded(
        &self,
        other: Option<&ItemStack>,
        items: &ItemRegistry,
    ) -> bool {
        self.tool.is_none_or(|tool| {
            other.is_some_and(|other| tool.accepts(*other, items))
        })
    }

    /// Resolve one file, which either works on what a hand gives or empties the station.
    /// Every step of a chain is a process of its own, and comes with its place in that
    /// chain.
    fn load(
        file: &PackFile<'_>,
        known: Known<'_>,
        id: ProcessId,
    ) -> Result<Vec<(Self, Option<usize>)>, ContentError> {
        let Known { blocks, items, .. } = known;
        let raw: ProcessFile = file.read()?;
        let recipes = RecipeLoader { file, items };
        let input = raw.input.map(|input| recipes.input(input, "input"));
        let input = input.transpose()?;
        let count = raw.tool.as_ref().and_then(|tool| tool.count);
        let tool = raw.tool.map(|tool| recipes.input(tool, "tool"));
        let tool = tool.transpose()?.map(|tool| tool.item);
        let steps = match (&raw.station, &raw.chain, &raw.becomes) {
            (Some(station), None, becomes) => {
                let becomes = becomes.as_ref();
                let becomes =
                    becomes.map(|name| file.block("becomes", name, blocks));
                let station = file.block("station", station, blocks)?;
                vec![(station, becomes.transpose()?)]
            },
            (None, Some(chain), None) if chain.len() > 1 => {
                let link = |(i, name): (usize, &String)| {
                    file.block(format!("chain[{i}]"), name, blocks)
                };
                let chain = chain.iter().enumerate().map(link);
                let chain = chain.collect::<Result<Vec<_>, _>>()?;
                let next = chain.iter().skip(1).map(|&next| Some(next));
                chain.iter().copied().zip(next).collect()
            },
            _ => {
                let reason = "expected a station, or else a chain of blocks";
                return Err(file.invalid("station", reason));
            },
        };
        let looks = |station| {
            let state = blocks.def(station)?.state.as_ref()?;
            Some(Arc::clone(&state.looks))
        };
        // A block that turns goes on facing the same way, see [`Self::next`].
        let turned = |&(station, becomes): &(_, Option<_>)| {
            let turns = |id| blocks.def(id).and_then(BlockDef::facing);
            let turns = |id| turns(id).is_some();
            becomes.is_some_and(|next| turns(station) != turns(next))
        };
        let turned = steps.iter().position(turned);
        // A chain names the wrong block itself.
        let link = |step| raw.chain.as_ref().map(|_| step);
        let place = Self::place(turned.and_then(link), 1, "becomes");
        let turns = steps.iter().all(|(_, becomes)| becomes.is_some());
        let outputs = raw.outputs.iter().enumerate();
        let outputs = outputs
            .map(|(i, it)| {
                // Juice runs into a barrel below, and nobody else hands out any liquid.
                recipes.product(it, &format!("outputs[{i}]"), true)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let wet = outputs.iter().filter(|it| items.is_liquid(it.0));
        let wet: Vec<_> = wet.collect();
        let barrels = blocks.iter().filter_map(|(_, def)| def.barrel());
        let holds = barrels.max().unwrap_or_default();
        let seconds = raw.seconds.unwrap_or_default();
        let faced = "expected two blocks that both have a facing, or none";
        file.check([(turned.is_none(), place, faced)])?;
        file.check([
            (
                input.is_some() == raw.seconds.is_some(),
                "seconds",
                "expected a time if and only if something goes in",
            ),
            (
                input.is_none() || (0.1..=60.).contains(&seconds),
                "seconds",
                "expected 0.1 to 60 seconds",
            ),
            (
                input.is_some() || turns,
                "becomes",
                "expected another block when an empty hand takes something out",
            ),
            (
                tool.is_none_or(|it| matches!(it, Ingredient::Tool(..))),
                "tool",
                "expected a kind of tool",
            ),
            (
                count.is_none_or(|count| count == 1),
                "tool.count",
                "one tool is enough for a batch",
            ),
            (
                tool.is_none() || input.is_some(),
                "tool",
                "an empty hand has to take things out without one",
            ),
            (
                !raw.crushes || input.is_some_and(|it| it.is_crushed(items)),
                "crushes",
                "expected an input of single pieces that a hammer can crush",
            ),
            (
                !raw.crushes || outputs.is_empty(),
                "outputs",
                "expected nothing besides what the input itself crushes into",
            ),
            (
                input.is_some() || wet.is_empty(),
                "outputs",
                "expected no liquid when an empty hand takes something out",
            ),
            (
                wet.windows(2).all(|it| {
                    it.first().map(|it| it.0) == it.last().map(|it| it.0)
                }) && wet.iter().map(|it| u32::from(it.1)).sum::<u32>()
                    <= holds.into(),
                "outputs",
                "expected a single liquid that fits into one barrel",
            ),
            (
                !outputs.is_empty() || turns || raw.crushes,
                "outputs",
                "expected something to come of it",
            ),
        ])?;
        let step = |(i, (station, becomes))| {
            let process = Self::builder()
                .id(id)
                .station(station)
                .looks(looks(station).unwrap_or_default())
                .input(input)
                .outputs(outputs.clone())
                .crushes(raw.crushes)
                .tool(tool)
                .becomes(becomes)
                .duration(Duration::from_secs_f64(seconds))
                .exposed(raw.exposed)
                .build();
            (process, link(i))
        };
        Ok(steps.into_iter().enumerate().map(step).collect())
    }

    /// Name the block of a chain that a step has at its beginning or its end, or else the
    /// field that says the same without a chain.
    fn place(step: Option<usize>, end: usize, field: &str) -> String {
        step.map_or_else(
            || field.to_owned(),
            |step| format!("chain[{}]", step + end),
        )
    }

    /// Tell whether the same hand at the same station could mean both.
    fn overlaps(&self, other: &Self, items: &ItemRegistry) -> bool {
        self.is_at(other.station)
            && match (self.input, other.input) {
                (Some(a), Some(b)) => a.item.overlaps(b.item, items),
                (a, b) => a == b,
            }
    }
}

impl Entry for Process {
    /// Finds the processes by their station, and by every other look of it.
    fn keys(&self) -> impl Iterator<Item = u16> {
        let turned = self.looks.iter().copied();
        let turned = turned.filter(|&look| look != self.station);
        std::iter::once(self.station)
            .chain(turned)
            .map(|block| block.0)
    }

    /// Translate everything that the process needs or makes.
    fn remapped(&self, ids: &Remap<'_>) -> Option<Self> {
        let mut process = self.clone();
        let Self {
            station,
            looks,
            input,
            outputs,
            becomes,
            // Tool kinds are the same everywhere.
            tool: _,
            crushes: _,
            id: _,
            exposed: _,
            duration: _,
        } = &mut process;
        for block in [station].into_iter().chain(becomes) {
            *block = (ids.block)(*block)?;
        }
        *looks = looks.iter().filter_map(|&look| (ids.block)(look)).collect();
        if let Some(input) = input {
            *input = input.remapped(ids)?;
        }
        for (output, _) in outputs {
            *output = (ids.item)(*output)?;
        }
        Some(process)
    }
}

impl PackBook for ProcessBook {
    const DIRECTORY: &'static str = "processing";

    /// Add one process, or every step of a chain.
    fn read(
        &mut self,
        file: &PackFile<'_>,
        known: Known<'_>,
    ) -> Result<(), ContentError> {
        let id = self.entries.last().map_or(0, |last| last.id.0 + 1);
        for (process, link) in Process::load(file, known, ProcessId(id))? {
            let items = known.items;

            file.check([
                (
                    !self
                        .at(process.station)
                        .any(|it| it.overlaps(&process, items)),
                    Process::place(link, 0, "input"),
                    "another process takes the same at this station",
                ),
                (
                    !self.is_endless(&process),
                    Process::place(link, 1, "becomes"),
                    "expected an end, but an empty hand would never stop here",
                ),
            ])?;
            self.push(process);
        }
        Ok(())
    }

    /// Leave out what the server does not know.
    fn remapped(&self, ids: &Remap<'_>) -> Self {
        Book::remapped(self, ids)
    }
}

impl ProcessBook {
    /// Tell whether an empty hand would come back to the same block with this process.
    ///
    /// The book itself has no such circle, so the search ends.
    fn is_endless(&self, process: &Process) -> bool {
        let taken = |it: &Process| it.becomes.filter(|_| it.input.is_none());
        let next = |&block: &BlockId| self.at(block).find_map(taken);
        std::iter::successors(taken(process), next)
            .any(|block| process.is_at(block))
    }

    /// List what a block is there for, whatever the hand holds.
    pub fn at(&self, station: BlockId) -> impl Iterator<Item = &Process> {
        self.about(station.0)
    }

    /// Find what this hand does at a block. The stack can still be too small for a batch.
    pub fn find(
        &self,
        station: BlockId,
        held: Option<&ItemStack>,
        items: &ItemRegistry,
    ) -> Option<&Process> {
        self.at(station)
            .find(|process| match (process.input, held) {
                (Some(input), Some(held)) => {
                    // A server can lack what comes out of a piece, which then stays whole.
                    let whole = process.crushes
                        && items
                            .def(held.item)
                            .is_none_or(|it| it.crushes.is_none());
                    !whole && input.item.accepts(*held, items)
                },
                (input, held) => input.is_none() && held.is_none(),
            })
    }
}
