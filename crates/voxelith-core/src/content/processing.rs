//! Read what players make of things at a block, such as a quern or a compost bin.
use std::time::Duration;

use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{
    BlockRegistry, Content, ContentError, ItemRegistry, RecipeInput,
    pack::{PackFile, PackLoader},
    recipes::{InputFile, OutputFile, RecipeLoader},
};
use crate::{BlockId, ItemId, ItemStack};

/// One thing that a player can do at a station.
///
/// With an input it takes a while, and the hand goes on as long as it holds enough. An
/// empty hand takes out what is ready with a single click.
#[derive(Debug, Clone, TypedBuilder)]
pub struct Process {
    pub station: BlockId,
    #[builder(default)]
    pub input: Option<RecipeInput>,
    pub outputs: Vec<(ItemId, u16)>,
    /// What the station turns into. Without it the station stays as it is.
    #[builder(default)]
    pub becomes: Option<BlockId>,
    /// How long one batch takes.
    pub duration: Duration,
}

/// Every process in pack and file order. No two of them share a station and an input.
#[derive(Debug, Clone, Default)]
pub struct ProcessBook(Vec<Process>);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProcessFile {
    station: Option<String>,
    /// Several stations in a row, each of which turns into the next one.
    chain: Option<Vec<String>>,
    input: Option<InputFile>,
    #[serde(default)]
    outputs: Vec<OutputFile>,
    becomes: Option<String>,
    seconds: Option<f32>,
}

impl Process {
    /// Make one batch, no fresher than what goes into it.
    pub fn products(
        &self,
        source: Option<&ItemStack>,
        content: &Content,
    ) -> Vec<ItemStack> {
        self.outputs
            .iter()
            .filter_map(|&(item, count)| {
                ItemStack::made_of(item, count, source.into_iter(), content)
            })
            .collect()
    }

    /// Resolve one file, which either works on what a hand gives or empties the station.
    /// Every step of a chain is a process of its own.
    fn load(
        file: &PackFile<'_>,
        blocks: &BlockRegistry,
        items: &ItemRegistry,
    ) -> Result<Vec<Self>, ContentError> {
        let raw: ProcessFile = file.read()?;
        let recipes = RecipeLoader { file, items };
        let input = raw.input.map(|input| recipes.input(input, "input"));
        let input = input.transpose()?;
        let steps = match (&raw.station, &raw.chain, &raw.becomes) {
            (Some(station), None, becomes) => {
                let becomes = becomes.as_ref();
                let becomes =
                    becomes.map(|name| file.block("becomes", name, blocks));
                let station = file.block("station", station, blocks)?;
                vec![(station, becomes.transpose()?)]
            },
            (None, Some(chain), None) if chain.len() > 1 => {
                let link = |name: &String| file.block("chain", name, blocks);
                let chain: Vec<_> =
                    chain.iter().map(link).collect::<Result<_, _>>()?;
                let next = chain.iter().skip(1).map(|&next| Some(next));
                chain.iter().copied().zip(next).collect()
            },
            _ => {
                let reason = "expected a station, or else a chain of blocks";
                return Err(file.invalid("station", reason));
            },
        };
        let turns = steps.iter().all(|(_, becomes)| becomes.is_some());
        let outputs = raw.outputs.iter().enumerate();
        let outputs = outputs
            .map(|(i, it)| recipes.output(it, &format!("outputs[{i}]")))
            .collect::<Result<Vec<_>, _>>()?;
        let seconds = raw.seconds.unwrap_or_default();
        let conflict = [
            (
                input.is_some() != raw.seconds.is_some(),
                "seconds",
                "expected a time if and only if something goes in",
            ),
            (
                input.is_some() && !(0.1..=60.).contains(&seconds),
                "seconds",
                "expected 0.1 to 60 seconds",
            ),
            (
                input.is_none() && !turns,
                "becomes",
                "expected another block when an empty hand takes something out",
            ),
            (
                outputs.is_empty() && !turns,
                "outputs",
                "expected something to come of it",
            ),
        ];
        if let Some((_, key, reason)) =
            conflict.into_iter().find(|(broken, ..)| *broken)
        {
            return Err(file.invalid(key, reason));
        }
        let step = |(station, becomes)| {
            Self::builder()
                .station(station)
                .input(input)
                .outputs(outputs.clone())
                .becomes(becomes)
                .duration(Duration::from_secs_f32(seconds))
                .build()
        };
        Ok(steps.into_iter().map(step).collect())
    }

    /// Tell whether the same hand at the same station could mean both.
    fn overlaps(&self, other: &Self, items: &ItemRegistry) -> bool {
        self.station == other.station
            && match (self.input, other.input) {
                (Some(a), Some(b)) => a.item.overlaps(b.item, items),
                (a, b) => a == b,
            }
    }
}

impl ProcessBook {
    /// Read the processes of all packs, whose blocks and items have IDs.
    pub(super) fn load(
        packs: &[PackLoader],
        blocks: &BlockRegistry,
        items: &ItemRegistry,
    ) -> Result<Self, ContentError> {
        let mut book = Self::default();
        for pack in packs {
            for file in pack.json_files("processing")? {
                for process in Process::load(&file, blocks, items)? {
                    if book.0.iter().any(|it| it.overlaps(&process, items)) {
                        let reason =
                            "another process takes the same at this station";
                        return Err(file.invalid("input", reason));
                    }
                    if book.is_endless(&process) {
                        let reason = "expected an end, but an empty hand would never stop here";
                        return Err(file.invalid("becomes", reason));
                    }
                    book.0.push(process);
                }
            }
        }
        Ok(book)
    }

    /// Tell whether an empty hand would come back to the same block with this process.
    ///
    /// The book itself has no such circle, so the search ends.
    fn is_endless(&self, process: &Process) -> bool {
        let taken = |it: &Process| it.becomes.filter(|_| it.input.is_none());
        let next = |&block: &BlockId| self.at(block).find_map(taken);
        std::iter::successors(taken(process), next)
            .any(|block| block == process.station)
    }

    /// Leave out what the server does not know.
    pub(super) fn remapped(
        &self,
        block: impl Fn(BlockId) -> Option<BlockId>,
        item: impl Fn(ItemId) -> Option<ItemId>,
    ) -> Self {
        let known = self.0.iter().filter_map(|process| {
            let mut process = process.clone();
            process.station = block(process.station)?;
            if let Some(becomes) = &mut process.becomes {
                *becomes = block(*becomes)?;
            }
            if let Some(input) = &mut process.input {
                input.item = input.item.remapped(&item)?;
            }
            for (output, _) in &mut process.outputs {
                *output = item(*output)?;
            }
            Some(process)
        });
        Self(known.collect())
    }

    /// List every process.
    pub fn all(&self) -> &[Process] {
        &self.0
    }

    /// List what a block is there for, whatever the hand holds.
    pub fn at(&self, station: BlockId) -> impl Iterator<Item = &Process> {
        self.0.iter().filter(move |it| it.station == station)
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
                (Some(input), Some(held)) => input.item.accepts(*held, items),
                (input, held) => input.is_none() && held.is_none(),
            })
    }
}
