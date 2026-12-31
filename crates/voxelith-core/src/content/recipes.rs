//! Validate and normalize recipe data before any gameplay code sees it.
use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, Visitor, value::MapAccessDeserializer},
};
use typed_builder::TypedBuilder;

use super::{
    ContentError, FoodDef, ItemDef, ItemId, ItemRegistry, TagId, ToolKind,
    def::Remap,
    index::Index,
    pack::{Known, PackBook, PackFile, PackLoader},
    variants::{Template, Variants},
};
use crate::ItemStack;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ingredient {
    Item(ItemId),
    /// Accept any stack of the declared group. `RecipeInput` tells how much it costs.
    Tag(TagId),
    /// Use a tool of this kind and of this tier or a better one.
    Tool(ToolKind, u8),
}

/// What one cell of a recipe takes from its stack in every batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecipeInput {
    pub item: Ingredient,
    pub count: u16,
}

impl From<Ingredient> for RecipeInput {
    /// Take a single item, or use a tool once.
    fn from(item: Ingredient) -> Self {
        Self { item, count: 1 }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecipeShape {
    Shaped {
        width: u8,
        height: u8,
        cells: Vec<Option<RecipeInput>>,
        // Reject extra grid items without rescanning the recipe on every preview.
        occupied_count: usize,
    },
    Shapeless(Vec<RecipeInput>),
}

#[derive(Debug, Clone, TypedBuilder)]
pub struct Recipe {
    pub shape: RecipeShape,
    pub output: (ItemId, u16),
    /// What a batch leaves besides its output, such as the empty vessel.
    #[builder(default)]
    pub byproduct: Option<(ItemId, u16)>,
    /// The input that lives on in the output with its contents, its age and its wear.
    #[builder(default)]
    pub carries: Option<ItemId>,
    /// The first input is something of metal that a tool takes apart. The thing itself says
    /// what comes of it.
    #[builder(default)]
    pub salvages: bool,
    /// Everything that gets the same coat of clay, ready for the water, as the first input
    /// does here. The output is that input.
    #[builder(default)]
    pub coats: Option<RecipeInput>,
    /// The first input takes the color of the second one, and stays what it is otherwise. The
    /// output is that input.
    #[builder(default)]
    pub dyes: bool,
    pub temporary: bool,
}

/// Every recipe in pack and file order. No two of them suit the same grid.
#[derive(Debug, Clone, Default)]
pub struct RecipeBook {
    recipes: Vec<Recipe>,
    /// The file of each recipe, to name both if another one contradicts it. Only the
    /// loader needs them, so a book for a server has none.
    files: Vec<PathBuf>,
    /// Finds the recipes by everything that can go into them, as a member of a group or as a
    /// tool as well.
    index: Index,
}

/// One input: an item code alone, or an object that names an item, a group or a tool.
// The derived function reads only the object. The trait below accepts the code as well.
#[derive(Clone, Default, Deserialize)]
#[serde(remote = "Self", default, deny_unknown_fields)]
pub(super) struct InputFile {
    pub(super) item: Option<String>,
    pub(super) tag: Option<String>,
    pub(super) tool: Option<ToolKind>,
    // Any tool of the kind will do without one.
    pub(super) tier: Option<u8>,
    pub(super) count: Option<u16>,
}

// An untagged enum discards nested errors, including the offending tool key.
struct InputVisitor;

impl<'de> Visitor<'de> for InputVisitor {
    type Value = InputFile;

    /// List the supported forms for invalid JSON values.
    fn expecting(
        &self,
        formatter: &mut std::fmt::Formatter<'_>,
    ) -> std::fmt::Result {
        formatter.write_str("an item code or an object")
    }

    /// Defer code resolution until the originating pack is available.
    fn visit_str<E>(self, code: &str) -> Result<Self::Value, E> {
        Ok(InputFile {
            item: Some(code.to_owned()),
            ..Default::default()
        })
    }

    /// Decode directly from the tracked map to preserve nested error paths.
    fn visit_map<A: MapAccess<'de>>(
        self,
        map: A,
    ) -> Result<Self::Value, A::Error> {
        InputFile::deserialize(MapAccessDeserializer::new(map))
    }
}

impl<'de> Deserialize<'de> for InputFile {
    /// Dispatch by JSON type without trying and discarding failed schemas.
    fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        de.deserialize_any(InputVisitor)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OutputFile {
    item: String,
    count: u16,
}

impl OutputFile {
    /// Find the item, whose definition may still be missing.
    pub(super) fn resolve(
        &self,
        key: &str,
        file: &PackFile<'_>,
        items: &ItemRegistry,
    ) -> Result<(ItemId, u16), ContentError> {
        let item = file.item(format!("{key}.item"), &self.item, items)?;
        Ok((item, self.count))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecipeFile {
    // Only a missing list denotes a single recipe. Explicit null is malformed.
    #[serde(default, deserialize_with = "PackFile::present")]
    variants: Option<Variants>,
    shape: Option<Vec<String>>,
    keys: Option<BTreeMap<char, InputFile>>,
    ingredients: Option<Vec<InputFile>>,
    output: Option<OutputFile>,
    // Each item of the group in the grid gives what a hammer makes of it.
    #[serde(default)]
    crushes: bool,
    // The tool takes everything apart that says what it contains.
    #[serde(default)]
    salvages: bool,
    // Each item of the first group gets a coat of the second ingredient.
    #[serde(default)]
    coats: bool,
    // The only ingredient gives its color to everything that takes one.
    #[serde(default)]
    dyes: bool,
    byproduct: Option<OutputFile>,
    carries: Option<String>,
    #[serde(default)]
    temporary: bool,
}

impl Template for RecipeFile {
    const CODE: &str = "output.item";

    /// Borrow the item that comes of it, in place of a code.
    fn code(&self) -> &str {
        self.output.as_ref().map_or("", |output| &output.item)
    }

    /// Lend the variants of the recipe.
    fn variants(&self) -> Option<&Variants> {
        self.variants.as_ref()
    }
}

impl RecipeFile {
    /// Tell whether the items themselves say what comes of them.
    fn is_bare(&self) -> bool {
        self.shape.is_none()
            && self.keys.is_none()
            && self.output.is_none()
            && self.byproduct.is_none()
            && self.carries.is_none()
    }
}

/// Resolve every nested reference of one file against the items.
pub(super) struct RecipeLoader<'a> {
    pub(super) file: &'a PackFile<'a>,
    pub(super) items: &'a ItemRegistry,
}

impl RecipeBook {
    /// Expose the validated recipes in deterministic pack and file order.
    pub fn all(&self) -> &[Recipe] {
        &self.recipes
    }

    /// Tell what a tool gets out of something of metal, if a recipe takes it apart.
    pub fn salvage(&self, item: ItemId) -> Option<(ItemId, u16)> {
        let piece = Ingredient::Item(item).into();
        let mut recipes = self.with(item).filter(|it| it.salvages);
        let recipe =
            recipes.find(|it| it.shape.inputs().next() == Some(piece))?;
        Some(recipe.output)
    }

    /// List the recipes that take an item, whatever else goes into them.
    fn with(&self, item: ItemId) -> impl Iterator<Item = &Recipe> {
        let places = self.index.places(item.0).iter();
        places.filter_map(|&place| self.recipes.get(place))
    }

    /// List the only recipes that this grid could suit, which are those that take the rarest
    /// ingredient in it.
    pub(crate) fn suited(
        &self,
        cells: &[Option<ItemStack>; 9],
    ) -> impl Iterator<Item = &Recipe> {
        let items = cells.iter().flatten().map(|stack| stack.item);
        let rarest = items.min_by_key(|item| self.index.places(item.0).len());
        rarest.into_iter().flat_map(|item| self.with(item))
    }
}

impl PackBook for RecipeBook {
    const DIRECTORY: &'static str = "recipes";

    /// Add a recipe that no grid could confuse with another one.
    fn read(
        &mut self,
        file: &PackFile<'_>,
        known: Known<'_>,
    ) -> Result<(), ContentError> {
        let items = known.items;
        let mut recipes = Vec::new();
        for (raw, file) in RecipeFile::read(file.clone())? {
            let file = &file;
            recipes.extend(RecipeLoader { file, items }.load(raw)?);
        }
        for recipe in recipes {
            let mut others = self.recipes.iter().zip(&self.files);
            if let Some((_, source)) =
                others.find(|(it, _)| recipe.shape.overlaps(&it.shape, items))
            {
                let key = match recipe.shape {
                    RecipeShape::Shaped { .. } => "shape",
                    RecipeShape::Shapeless(_) => "ingredients",
                };
                let source = source.display();
                let reason = format!("ambiguous recipe, also matches {source}");
                return Err(file.invalid(key, reason));
            }
            self.recipes.push(recipe);
            self.files.push(file.path.clone());
        }
        Ok(())
    }

    /// Omit recipes with anything that the server does not know.
    fn remapped(&self, ids: &Remap<'_>) -> Self {
        let mut recipes = Vec::new();
        let known = self.recipes.iter().map(|recipe| {
            recipes.push(recipe.remapped(ids)?);
            Some(recipes.len() - 1)
        });
        let places: Vec<_> = known.collect();
        // Groups and kinds of tools have the same members everywhere.
        let index = self.index.remapped(
            |item| (ids.item)(ItemId(item)).map(|item| item.0),
            |place| places.get(place).copied().flatten(),
        );
        Self {
            recipes,
            files: Vec::new(),
            index,
        }
    }

    /// Read every recipe, and then sort them by what goes into them.
    fn load(
        packs: &[PackLoader],
        known: Known<'_>,
    ) -> Result<Self, ContentError> {
        let mut book = Self::default();
        for file in PackLoader::files(packs, Self::DIRECTORY)? {
            book.read(&file, known)?;
        }
        for (place, recipe) in book.recipes.iter().enumerate() {
            for input in recipe.shape.inputs() {
                if let Ingredient::Item(item) = input.item {
                    book.index.add(item.0, place);
                    continue;
                }
                for (item, def) in known.items.iter() {
                    if input.item.matches(item, def) {
                        book.index.add(item.0, place);
                    }
                }
            }
        }
        Ok(book)
    }
}

impl Recipe {
    /// Translate everything that goes in and comes out.
    fn remapped(&self, ids: &Remap<'_>) -> Option<Self> {
        let mut recipe = self.clone();
        let Self {
            shape,
            output: (output, _),
            byproduct,
            carries,
            salvages: _,
            coats,
            dyes: _,
            temporary: _,
        } = &mut recipe;
        *output = (ids.item)(*output)?;
        let byproduct = byproduct.iter_mut().map(|(item, _)| item);
        for item in byproduct.chain(carries) {
            *item = (ids.item)(*item)?;
        }
        let (cells, loose): (&mut [_], &mut [_]) = match shape {
            RecipeShape::Shaped { cells, .. } => (cells, &mut []),
            RecipeShape::Shapeless(inputs) => (&mut [], inputs),
        };
        for input in cells.iter_mut().flatten().chain(loose).chain(coats) {
            *input = input.remapped(ids)?;
        }
        Some(recipe)
    }
}

impl RecipeLoader<'_> {
    /// Resolve the recipe, or one for each thing that a hammer crushes, a chisel takes apart or
    /// a dye colors.
    fn load(&self, raw: RecipeFile) -> Result<Vec<Recipe>, ContentError> {
        if raw.dyes {
            return self.dye(raw);
        }
        if raw.salvages {
            return self.salvage(raw);
        }
        if raw.coats {
            return self.coat(raw);
        }
        if !raw.crushes {
            return Ok(vec![self.recipe(raw)?]);
        }
        let reason = "expected nothing but ingredients beside it";
        self.file.check([(raw.is_bare(), "crushes", reason)])?;
        let inputs = self.loose(raw.ingredients.unwrap_or_default())?;
        // Whatever a hammer crushes a part of is what the file means, right or wrong.
        let mut places = inputs
            .iter()
            .enumerate()
            .filter(|(_, it)| it.item.crushes(self.items) != Ok(false));
        let (
            Some((
                place,
                &RecipeInput {
                    item: piece,
                    count: 1,
                },
            )),
            None,
        ) = (places.next(), places.next())
        else {
            let reason = "expected exactly one piece that a hammer can crush";
            return Err(self.file.invalid("ingredients", reason));
        };
        if let Err(whole) = piece.crushes(self.items) {
            let reason = format!("no hammer can crush {whole}");
            return Err(self.file.invalid("crushes", reason));
        }
        let pieces = piece.members(self.items).filter_map(|(id, def)| {
            let mut inputs = inputs.clone();
            *inputs.get_mut(place)? = Ingredient::Item(id).into();
            Some(
                Recipe::builder()
                    .shape(RecipeShape::Shapeless(inputs))
                    .output(def.crushes?)
                    .temporary(raw.temporary)
                    .build(),
            )
        });
        Ok(pieces.collect())
    }

    /// List a recipe for everything with metal in it, which joins the tool that takes it apart.
    fn salvage(&self, raw: RecipeFile) -> Result<Vec<Recipe>, ContentError> {
        let bare = raw.is_bare() && !raw.crushes && !raw.coats;
        let inputs = self.loose(raw.ingredients.unwrap_or_default())?;
        let tool = match inputs.as_slice() {
            [tool] if matches!(tool.item, Ingredient::Tool(..)) => Some(*tool),
            _ => None,
        };
        let Some(tool) = tool.filter(|_| bare) else {
            let reason = "expected nothing but one tool beside it";
            return Err(self.file.invalid("salvages", reason));
        };
        let pieces = self.items.iter().filter_map(|(id, def)| {
            let output = def.salvage()?;
            let piece = Ingredient::Item(id).into();
            Some(
                Recipe::builder()
                    .shape(RecipeShape::Shapeless(vec![piece, tool]))
                    .output(output)
                    .salvages(true)
                    .temporary(raw.temporary)
                    .build(),
            )
        });
        let pieces: Vec<_> = pieces.collect();
        let reason = "nothing contains any metal that a chisel gets out";
        self.file
            .check([(!pieces.is_empty(), "salvages", reason)])?;
        Ok(pieces)
    }

    /// List a recipe for everything in the first group, which gets a coat of the other
    /// ingredient and stays what it is.
    fn coat(&self, raw: RecipeFile) -> Result<Vec<Recipe>, ContentError> {
        let bare = raw.is_bare() && !raw.crushes;
        let inputs = self.loose(raw.ingredients.unwrap_or_default())?;
        let (Some(group), Some(coat), None, true) =
            (inputs.first(), inputs.get(1), inputs.get(2), bare)
        else {
            let reason = "expected nothing but a group and its coat beside it";
            return Err(self.file.invalid("coats", reason));
        };
        let apart = !group.item.overlaps(coat.item, self.items);
        let metal = group.item.members(self.items).all(|(_, def)| {
            self.items.is_tagged(def, crate::Content::HARDENS)
                && def.contains.is_some()
                && def.tool.is_none()
        });
        self.file.check([
            (
                group.count == 1 && apart,
                "ingredients",
                "expected one piece and something else to coat it with",
            ),
            (
                metal,
                "ingredients",
                "expected only pieces of metal that water hardens and that are no tools yet",
            ),
        ])?;
        let pieces = group.item.members(self.items).map(|(id, _)| {
            Recipe::builder()
                .shape(RecipeShape::Shapeless(vec![
                    Ingredient::Item(id).into(),
                    *coat,
                ]))
                .output((id, 1))
                .coats(Some(*group))
                .temporary(raw.temporary)
                .build()
        });
        Ok(pieces.collect())
    }

    /// List a recipe for everything that takes a color, which joins the dye.
    fn dye(&self, raw: RecipeFile) -> Result<Vec<Recipe>, ContentError> {
        let bare = raw.is_bare() && !raw.crushes && !raw.salvages && !raw.coats;
        let inputs = self.loose(raw.ingredients.unwrap_or_default())?;
        let colors = |it: &RecipeInput| {
            it.item
                .members(self.items)
                .all(|(_, def)| def.dye.is_some())
        };
        let dye = match inputs.as_slice() {
            [dye] if bare && colors(dye) => *dye,
            _ => {
                let reason = "expected nothing but one dye beside it";
                return Err(self.file.invalid("dyes", reason));
            },
        };
        let pieces = self.items.iter().filter(|(_, def)| def.dyeable);
        let pieces = pieces.map(|(id, _)| {
            let piece = Ingredient::Item(id).into();
            Recipe::builder()
                .shape(RecipeShape::Shapeless(vec![piece, dye]))
                .output((id, 1))
                .dyes(true)
                .temporary(raw.temporary)
                .build()
        });
        let pieces: Vec<_> = pieces.collect();
        let reason = "nothing takes a color";
        self.file.check([(!pieces.is_empty(), "dyes", reason)])?;
        Ok(pieces)
    }

    /// Resolve ingredients that can lie anywhere in the grid.
    fn loose(
        &self,
        inputs: Vec<InputFile>,
    ) -> Result<Vec<RecipeInput>, ContentError> {
        if !(1..=9).contains(&inputs.len()) {
            let reason = "expected 1..=9 ingredients";
            return Err(self.file.invalid("ingredients", reason));
        }
        let inputs = inputs.into_iter().enumerate();
        inputs
            .map(|(index, input)| {
                self.input(input, &format!("ingredients[{index}]"))
            })
            .collect()
    }

    /// Resolve the output and require exactly one input representation.
    fn recipe(&self, raw: RecipeFile) -> Result<Recipe, ContentError> {
        let output = raw.output.ok_or_else(|| {
            self.file
                .invalid("output", "expected something to come of it")
        })?;
        let carries = raw
            .carries
            .map(|name| self.file.item("carries", &name, self.items))
            .transpose()?;
        // Only the contents of another meal make a new one here.
        let output = match carries {
            Some(_) => self.stack(&output, "output")?,
            None => self.output(&output, "output")?,
        };
        let (made, count) = output;
        let byproduct = raw.byproduct.as_ref();
        let byproduct = byproduct
            .map(|it| self.output(it, "byproduct"))
            .transpose()?;
        let shape = match (raw.shape, raw.keys, raw.ingredients) {
            (Some(rows), Some(keys), None) => self.shaped(rows, keys)?,
            (None, None, Some(inputs)) => {
                RecipeShape::Shapeless(self.loose(inputs)?)
            },
            _ => {
                return Err(self.file.invalid(
                    "shape/keys/ingredients",
                    "expected shape and keys or ingredients",
                ));
            },
        };
        // One stack cannot live on in two, and somebody has to put it in.
        if let Some(carried) = carries
            && (count != 1
                || shape
                    .inputs()
                    .filter(|it| *it == Ingredient::Item(carried).into())
                    .count()
                    != 1)
        {
            return Err(self.file.invalid(
                "carries",
                "expected one output and exactly one such input",
            ));
        }
        if let Some(carried) = carries
            && !self.suits(carried, made)
        {
            return Err(self.file.invalid(
                "carries",
                "expected an output that lasts as long, and takes a meal in the same vessel",
            ));
        }
        Ok(Recipe::builder()
            .shape(shape)
            .output(output)
            .byproduct(byproduct)
            .carries(carries)
            .temporary(raw.temporary)
            .build())
    }

    /// Tell whether one item can go on as another one, with the same wear and the same
    /// contents.
    ///
    /// Plain food would keep the ingredients of a meal on top of its own value, and a
    /// meal without ingredients is worth nothing. Nothing goes on as a liquid.
    fn suits(&self, carried: ItemId, made: ItemId) -> bool {
        let traits = |item| {
            let def = self.items.def(item)?;
            let meal = def.food.filter(FoodDef::is_meal);
            Some((def.durability(), meal.map(|food| food.rots_into)))
        };
        traits(carried) == traits(made) && !self.items.is_liquid(made)
    }

    /// Resolve something that a batch makes anew.
    pub(super) fn output(
        &self,
        output: &OutputFile,
        path: &str,
    ) -> Result<(ItemId, u16), ContentError> {
        self.product(output, path, false)
    }

    /// Resolve what comes out of some work, which can be a liquid only where something catches
    /// that.
    pub(super) fn product(
        &self,
        output: &OutputFile,
        path: &str,
        wet: bool,
    ) -> Result<(ItemId, u16), ContentError> {
        let made = self.stack(output, path)?;
        if !wet || !self.items.is_liquid(made.0) {
            let key = format!("{path}.item");
            self.file.check_product(&key, made.0, self.items)?;
        }
        Ok(made)
    }

    /// Resolve an item with a count that fits one stack.
    pub(super) fn stack(
        &self,
        output: &OutputFile,
        path: &str,
    ) -> Result<(ItemId, u16), ContentError> {
        let (item, count) = output.resolve(path, self.file, self.items)?;
        let limit = self.items.def(item).map_or(0, |def| def.max_stack);
        if (1..=limit).contains(&count) {
            Ok((item, count))
        } else {
            Err(self.file.invalid(
                format!("{path}.count"),
                "output must fit one nonempty stack",
            ))
        }
    }

    /// Resolve item and tag names, while tools stay a kind and a tier.
    pub(super) fn input(
        &self,
        input: InputFile,
        path: &str,
    ) -> Result<RecipeInput, ContentError> {
        let item = match (input.item, input.tag, input.tool) {
            (Some(name), None, None) => {
                Ingredient::Item(self.file.item(path, &name, self.items)?)
            },
            (None, Some(name), None) => Ingredient::Tag(self.file.tag(
                format!("{path}.tag"),
                &name,
                self.items,
            )?),
            (None, None, Some(tool)) => {
                Ingredient::Tool(tool, input.tier.unwrap_or(0))
            },
            _ => {
                return Err(self
                    .file
                    .invalid(path, "expected exactly one item, tag or tool"));
            },
        };
        if input.tier.is_some() && !matches!(item, Ingredient::Tool(..)) {
            let reason = "only tools have a tier";
            return Err(self.file.invalid(format!("{path}.tier"), reason));
        }
        let count = input.count.unwrap_or(1);
        if !item.stacks(count, self.items) {
            return Err(self.file.invalid(
                format!("{path}.count"),
                "expected a count that fits one nonempty stack",
            ));
        }
        if matches!(item, Ingredient::Tool(..)) {
            let mut tools = item.members(self.items).peekable();
            self.file.check([
                (
                    tools.peek().is_some(),
                    format!("{path}.tool"),
                    "no item is a tool of this kind and tier",
                ),
                // A batch wears one tool down, and the others of its stack with it.
                (
                    tools.all(|(_, def)| def.max_stack == 1),
                    format!("{path}.tool"),
                    "expected a kind of tool that never stacks",
                ),
            ])?;
        }
        Ok(RecipeInput { item, count })
    }

    /// Bound the original rectangle first, then trim only empty outer rows and columns.
    fn shaped(
        &self,
        rows: Vec<String>,
        keys: BTreeMap<char, InputFile>,
    ) -> Result<RecipeShape, ContentError> {
        if !(1..=3).contains(&rows.len()) {
            return Err(self.file.invalid("shape", "expected 1..=3 rows"));
        }
        let mut symbols = BTreeMap::new();
        for (key, input) in keys {
            if key == ' ' || !rows.iter().any(|row| row.contains(key)) {
                return Err(self.file.invalid(
                    format!("keys.{key}"),
                    "reserved or unused shape key",
                ));
            }
            symbols.insert(key, self.input(input, &format!("keys.{key}"))?);
        }
        let mut grid = [[None; 3]; 3];
        let (mut left, mut top, mut right, mut bottom) = (3, 3, 0, 0);
        let width = rows.first().expect("nonempty shape").chars().count();
        for (y, (row, line)) in rows.iter().zip(&mut grid).enumerate() {
            if !(1..=3).contains(&width) || row.chars().count() != width {
                return Err(self.file.invalid(
                    format!("shape[{y}]"),
                    "expected equal widths in 1..=3",
                ));
            }
            for (x, (key, cell)) in row.chars().zip(line).enumerate() {
                if key == ' ' {
                    continue;
                }
                let input = symbols.get(&key).ok_or_else(|| {
                    self.file.invalid(
                        format!("shape[{y}][{x}]"),
                        format!("unknown key {key}"),
                    )
                })?;
                *cell = Some(*input);
                left = left.min(x);
                right = right.max(x + 1);
                top = top.min(y);
                bottom = bottom.max(y + 1);
            }
        }
        if bottom == 0 {
            return Err(self.file.invalid("shape", "empty recipe"));
        }
        let cells: Vec<_> = grid
            .into_iter()
            .take(bottom)
            .skip(top)
            .flat_map(|row| row.into_iter().take(right).skip(left))
            .collect();
        Ok(RecipeShape::Shaped {
            width: (right - left) as u8,
            height: (bottom - top) as u8,
            occupied_count: cells.iter().flatten().count(),
            cells,
        })
    }
}

impl Ingredient {
    /// Translate an item to the server's IDs, unless the server does not know it.
    pub(super) fn remapped(self, ids: &Remap<'_>) -> Option<Self> {
        match self {
            Self::Item(id) => (ids.item)(id).map(Self::Item),
            // Tag IDs and tool kinds are local predicates, independent of wire order.
            Self::Tag(_) | Self::Tool(..) => Some(self),
        }
    }

    /// Share the same membership rules between recipe validation and live crafting.
    pub fn matches(self, id: ItemId, def: &ItemDef) -> bool {
        match self {
            Self::Item(item) => id == item,
            Self::Tag(tag) => def.tags.contains(&tag),
            Self::Tool(kind, tier) => def
                .tool
                .as_ref()
                .is_some_and(|it| it.kind() == kind && it.tier >= tier),
        }
    }

    /// List everything that it accepts.
    pub(crate) fn members(
        self,
        items: &ItemRegistry,
    ) -> impl Iterator<Item = (ItemId, &ItemDef)> {
        let all = items.iter();
        all.filter(move |&(id, def)| self.matches(id, def))
    }

    /// Check that every matching stack can hold this many items.
    pub(super) fn stacks(self, count: u16, items: &ItemRegistry) -> bool {
        let mut stacks = self.members(items);
        count > 0 && stacks.all(|(_, def)| count <= def.max_stack)
    }

    /// Tell whether a hammer crushes what goes in here, whichever it is. A group of which it
    /// leaves some whole is neither, and then this names the first of those.
    fn crushes(self, items: &ItemRegistry) -> Result<bool, &str> {
        let whole = |def: &ItemDef| def.crushes.is_none();
        let mut spared = self.members(items).filter(|(_, def)| whole(def));
        let any = self.members(items).any(|(_, def)| !whole(def));
        match spared.next() {
            Some((_, def)) if any => Err(&def.code),
            _ => Ok(any),
        }
    }

    /// Only tool predicates charge wear and therefore require a usable tool.
    pub fn accepts(self, stack: ItemStack, items: &ItemRegistry) -> bool {
        stack.count > 0
            && match self {
                // Nobody works with a broken tool.
                Self::Tool(..) if stack.usable_tool(items).is_none() => false,
                _ => items
                    .def(stack.item)
                    .is_some_and(|def| self.matches(stack.item, def)),
            }
    }

    /// Distinct tags can intersect each other or a tool kind through a common item.
    pub(super) fn overlaps(self, other: Self, items: &ItemRegistry) -> bool {
        match (self, other) {
            (Self::Item(id), input) | (input, Self::Item(id)) => {
                items.def(id).is_some_and(|def| input.matches(id, def))
            },
            // The better tool serves for both tiers.
            (Self::Tool(a, _), Self::Tool(b, _)) => a == b,
            _ => items.iter().any(|(id, def)| {
                self.matches(id, def) && other.matches(id, def)
            }),
        }
    }
}

impl RecipeInput {
    /// Tell whether it is one piece of something that a hammer crushes, whichever it is.
    pub(super) fn is_crushed(self, items: &ItemRegistry) -> bool {
        self.count == 1 && self.item.crushes(items) == Ok(true)
    }

    /// Translate what goes in. The count stays.
    pub(super) fn remapped(self, ids: &Remap<'_>) -> Option<Self> {
        let Self { item, count } = self;
        let item = item.remapped(ids)?;
        Some(Self { item, count })
    }

    /// Require a whole batch from this stack.
    pub(crate) fn accepts(
        self,
        stack: ItemStack,
        items: &ItemRegistry,
    ) -> bool {
        stack.count >= self.count && self.item.accepts(stack, items)
    }

    /// Find a distinct target for this input, moving earlier matches if necessary.
    fn assign<T>(
        self,
        targets: &[T],
        owners: &mut [Option<Self>; 9],
        visited: &mut u16,
        accepts: &impl Fn(Self, &T) -> bool,
    ) -> bool {
        // Both recipes and grids have at most nine cells. Visit each target once
        // per search and only write assignments on a successful path.
        for (i, (target, owner)) in targets.iter().zip(*owners).enumerate() {
            let bit = 1 << i;
            if *visited & bit != 0 || !accepts(self, target) {
                continue;
            }
            *visited |= bit;
            if let Some(previous) = owner
                && !previous.assign(targets, owners, visited, accepts)
            {
                continue;
            }
            *owners.get_mut(i).expect("paired grid cell") = Some(self);
            return true;
        }
        false
    }
}

/// Compute the translation and occupancy once for the entire recipe search.
pub(crate) struct RecipeGrid<'a> {
    slots: &'a [Option<ItemStack>; 9],
    origin: (usize, usize),
    count: usize,
}

impl<'a> RecipeGrid<'a> {
    /// Trim empty borders just like the loader, skipping empty grids entirely.
    pub(crate) fn new(slots: &'a [Option<ItemStack>; 9]) -> Option<Self> {
        let mut origin = (3, 3);
        let mut count = 0;
        for (i, slot) in slots.iter().enumerate() {
            if slot.is_some() {
                origin.0 = origin.0.min(i % 3);
                origin.1 = origin.1.min(i / 3);
                count += 1;
            }
        }
        (count > 0).then_some(Self {
            slots,
            origin,
            count,
        })
    }
}

impl RecipeShape {
    /// Count the occupied cells.
    fn len(&self) -> usize {
        match self {
            Self::Shaped { occupied_count, .. } => *occupied_count,
            Self::Shapeless(inputs) => inputs.len(),
        }
    }

    /// List what goes into the grid, one entry for each occupied cell.
    pub fn inputs(&self) -> impl Iterator<Item = RecipeInput> {
        let (cells, loose): (&[Option<_>], &[_]) = match self {
            Self::Shaped { cells, .. } => (cells, &[]),
            Self::Shapeless(inputs) => (&[], inputs),
        };
        cells.iter().flatten().chain(loose).copied()
    }

    /// Assign each occupied slot its exact consumption or tool-wear cost.
    pub(crate) fn costs(
        &self,
        items: &ItemRegistry,
        grid: &RecipeGrid<'_>,
    ) -> Option<[Option<RecipeInput>; 9]> {
        let occupied = grid
            .slots
            .iter()
            .enumerate()
            .filter_map(|(i, slot)| slot.map(|stack| (i, stack)));
        let (left, top) = grid.origin;
        let mut costs = [None; 9];
        match self {
            RecipeShape::Shaped {
                width,
                height,
                cells,
                occupied_count,
            } => {
                let width = usize::from(*width);
                if left + width > 3
                    || top + usize::from(*height) > 3
                    || *occupied_count != grid.count
                {
                    return None;
                }
                for (i, stack) in occupied {
                    let x = i % 3 - left;
                    let y = i / 3 - top;
                    if x >= width {
                        return None;
                    }
                    let input = (*cells.get(y * width + x)?)?;
                    if !input.accepts(stack, items) {
                        return None;
                    }
                    *costs.get_mut(i)? = Some(input);
                }
            },
            RecipeShape::Shapeless(inputs) => {
                if inputs.len() != grid.count {
                    return None;
                }
                // Later matches can displace earlier ones. Assign tools first
                // so materials retain first choice when both can use a slot.
                let tool = |input: &&RecipeInput| {
                    matches!(input.item, Ingredient::Tool(..))
                };
                let tools = inputs.iter().filter(tool);
                let materials = inputs.iter().filter(|input| !tool(input));
                let accepts = |input: RecipeInput, slot: &Option<ItemStack>| {
                    slot.is_some_and(|stack| input.accepts(stack, items))
                };
                for input in tools.chain(materials) {
                    if !input.assign(grid.slots, &mut costs, &mut 0, &accepts) {
                        return None;
                    }
                }
            },
        }
        Some(costs)
    }

    /// Compare translated rectangles positionally, or multisets if either ignores positions.
    ///
    /// Counts make no difference, because a large stack satisfies every smaller one.
    fn overlaps(&self, other: &Self, items: &ItemRegistry) -> bool {
        if let (
            Self::Shaped {
                width,
                height,
                cells,
                ..
            },
            Self::Shaped {
                width: w,
                height: h,
                cells: rhs,
                ..
            },
        ) = (self, other)
        {
            return width == w
                && height == h
                && cells.iter().zip(rhs).all(|(a, b)| match (a, b) {
                    (Some(a), Some(b)) => a.item.overlaps(b.item, items),
                    _ => a == b,
                });
        }
        // Most pairs differ in this, long before anybody has to look at the inputs.
        if self.len() != other.len() {
            return false;
        }
        let right: Vec<_> = other.inputs().collect();
        // As in live crafting, overlapping groups rule out a greedy pairing.
        let mut matched = [None; 9];
        self.inputs().all(|input| {
            input.assign(&right, &mut matched, &mut 0, &|a, b| {
                a.item.overlaps(b.item, items)
            })
        })
    }
}
