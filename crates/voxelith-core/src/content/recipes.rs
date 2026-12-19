//! Validate and normalize recipe data before any gameplay code sees it.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, Visitor, value::MapAccessDeserializer},
};
use typed_builder::TypedBuilder;

use super::{ContentError, ItemId, ItemRegistry, PackLoader, ToolKind};
use crate::ItemStack;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ingredient {
    Item(ItemId),
    Tool(ToolKind),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecipeShape {
    Shaped {
        width: u8,
        height: u8,
        cells: Vec<Option<Ingredient>>,
        // Reject extra grid items without rescanning the recipe on every preview.
        occupied_count: usize,
    },
    Shapeless(Vec<Ingredient>),
}

#[derive(Debug, Clone)]
pub struct Recipe {
    pub shape: RecipeShape,
    pub output: (ItemId, u16),
    pub temporary: bool,
}

#[derive(Debug, Clone)]
pub struct RecipeBook(Vec<Recipe>);

enum IngredientFile {
    Item(String),
    Tool(ToolKind),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ToolInput {
    tool: ToolKind,
}

// An untagged enum discards nested errors, including the offending tool key.
struct IngredientVisitor;

impl<'de> Visitor<'de> for IngredientVisitor {
    type Value = IngredientFile;

    /// Describe both supported representations for invalid JSON values.
    fn expecting(
        &self,
        formatter: &mut std::fmt::Formatter<'_>,
    ) -> std::fmt::Result {
        formatter.write_str("an item code or a tool object")
    }

    /// Defer code resolution until the originating pack is available.
    fn visit_str<E>(self, code: &str) -> Result<Self::Value, E> {
        Ok(IngredientFile::Item(code.to_owned()))
    }

    /// Decode directly from the tracked map to preserve nested error paths.
    fn visit_map<A: MapAccess<'de>>(
        self,
        map: A,
    ) -> Result<Self::Value, A::Error> {
        let input = ToolInput::deserialize(MapAccessDeserializer::new(map))?;
        Ok(IngredientFile::Tool(input.tool))
    }
}

impl<'de> Deserialize<'de> for IngredientFile {
    /// Dispatch by JSON type without trying and discarding failed schemas.
    fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        de.deserialize_any(IngredientVisitor)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OutputFile {
    item: String,
    count: u16,
}

#[derive(Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
struct RecipeFile {
    #[builder(default)]
    shape: Option<Vec<String>>,
    #[builder(default)]
    keys: Option<BTreeMap<char, IngredientFile>>,
    #[builder(default)]
    ingredients: Option<Vec<IngredientFile>>,
    output: OutputFile,
    #[serde(default)]
    temporary: bool,
}

/// Borrow the originating pack and path for every nested reference.
struct RecipeLoader<'a> {
    file: &'a Path,
    items: &'a ItemRegistry,
    namespace: &'a str,
}

impl RecipeBook {
    /// Omit local recipes whose inputs or output are absent from the negotiated subset.
    pub(super) fn remapped(
        &self,
        resolve: impl Fn(ItemId) -> Option<ItemId>,
    ) -> Self {
        let mut recipes = self.clone();
        recipes.0.retain_mut(|recipe| {
            let Some(output) = resolve(recipe.output.0) else {
                return false;
            };
            recipe.output.0 = output;
            let remap = |ingredient: &mut Ingredient| {
                if let Ingredient::Item(id) = ingredient {
                    let Some(mapped) = resolve(*id) else {
                        return false;
                    };
                    *id = mapped;
                }
                true
            };
            match &mut recipe.shape {
                RecipeShape::Shaped { cells, .. } => {
                    cells.iter_mut().flatten().all(remap)
                },
                RecipeShape::Shapeless(inputs) => inputs.iter_mut().all(remap),
            }
        });
        recipes
    }

    /// Expose the validated recipes in deterministic pack and file order.
    pub fn all(&self) -> &[Recipe] {
        &self.0
    }

    /// Retain source paths only while checking for conflicting definitions.
    pub(super) fn load(
        packs: &[PackLoader],
        items: &ItemRegistry,
    ) -> Result<Self, ContentError> {
        let mut recipes: Vec<(Recipe, PathBuf)> = Vec::new();
        for pack in packs {
            for file in pack.json_files("recipes", true)? {
                let loader = RecipeLoader {
                    file: &file,
                    items,
                    namespace: &pack.id,
                };
                let recipe = loader.load()?;
                if let Some((_, source)) = recipes.iter().find(|(other, _)| {
                    recipe.shape.overlaps(&other.shape, items)
                }) {
                    let key = match recipe.shape {
                        RecipeShape::Shaped { .. } => "shape",
                        RecipeShape::Shapeless(_) => "ingredients",
                    };
                    return Err(ContentError::invalid(
                        &file,
                        key,
                        format!(
                            "ambiguous recipe, also matches {}",
                            source.display()
                        ),
                    ));
                }
                recipes.push((recipe, file));
            }
        }
        Ok(Self(
            recipes.into_iter().map(|(recipe, _)| recipe).collect(),
        ))
    }
}

impl RecipeLoader<'_> {
    /// Resolve the output and require exactly one input representation.
    fn load(&self) -> Result<Recipe, ContentError> {
        let raw: RecipeFile = PackLoader::read_json(self.file)?;
        let item = self.items.resolve(
            self.file,
            "output.item",
            self.namespace,
            &raw.output.item,
        )?;
        let count = raw.output.count;
        if count == 0
            || self
                .items
                .def(item)
                .is_some_and(|def| count > def.max_stack)
        {
            return Err(ContentError::invalid(
                self.file,
                "output.count",
                "output must fit one nonempty stack",
            ));
        }
        let shape = match (raw.shape, raw.keys, raw.ingredients) {
            (Some(rows), Some(keys), None) => self.shaped(rows, keys)?,
            (None, None, Some(inputs)) => {
                if !(1..=9).contains(&inputs.len()) {
                    return Err(ContentError::invalid(
                        self.file,
                        "ingredients",
                        "expected 1..=9 ingredients",
                    ));
                }
                let cells = inputs
                    .into_iter()
                    .enumerate()
                    .map(|(index, input)| {
                        self.ingredient(input, format!("ingredients[{index}]"))
                    })
                    .collect::<Result<_, _>>()?;
                RecipeShape::Shapeless(cells)
            },
            _ => {
                return Err(ContentError::invalid(
                    self.file,
                    "shape/keys/ingredients",
                    "expected shape and keys or ingredients",
                ));
            },
        };
        Ok(Recipe {
            shape,
            output: (item, count),
            temporary: raw.temporary,
        })
    }

    /// Resolve concrete item names while retaining tier-independent tool predicates.
    fn ingredient(
        &self,
        input: IngredientFile,
        path: String,
    ) -> Result<Ingredient, ContentError> {
        match input {
            IngredientFile::Item(name) => self
                .items
                .resolve(self.file, path, self.namespace, &name)
                .map(Ingredient::Item),
            IngredientFile::Tool(tool) => Ok(Ingredient::Tool(tool)),
        }
    }

    /// Bound the original rectangle first, then trim only empty outer rows and columns.
    fn shaped(
        &self,
        rows: Vec<String>,
        keys: BTreeMap<char, IngredientFile>,
    ) -> Result<RecipeShape, ContentError> {
        if !(1..=3).contains(&rows.len()) {
            return Err(ContentError::invalid(
                self.file,
                "shape",
                "expected 1..=3 rows",
            ));
        }
        let mut symbols = BTreeMap::new();
        for (key, input) in keys {
            if key == ' ' || !rows.iter().any(|row| row.contains(key)) {
                return Err(ContentError::invalid(
                    self.file,
                    format!("keys.{key}"),
                    "reserved or unused shape key",
                ));
            }
            symbols.insert(key, self.ingredient(input, format!("keys.{key}"))?);
        }
        let mut grid = [[None; 3]; 3];
        let (mut left, mut top, mut right, mut bottom) = (3, 3, 0, 0);
        let width = rows.first().expect("nonempty shape").chars().count();
        for (y, (row, line)) in rows.iter().zip(&mut grid).enumerate() {
            if !(1..=3).contains(&width) || row.chars().count() != width {
                return Err(ContentError::invalid(
                    self.file,
                    format!("shape[{y}]"),
                    "expected equal widths in 1..=3",
                ));
            }
            for (x, (key, cell)) in row.chars().zip(line).enumerate() {
                if key == ' ' {
                    continue;
                }
                let input = symbols.get(&key).ok_or_else(|| {
                    ContentError::invalid(
                        self.file,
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
            return Err(ContentError::invalid(
                self.file,
                "shape",
                "empty recipe",
            ));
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
    /// Match a concrete item or a usable tool of any tier.
    fn accepts(self, stack: ItemStack, items: &ItemRegistry) -> bool {
        if stack.count == 0 {
            return false;
        }
        match self {
            Ingredient::Item(id) => stack.item == id,
            Ingredient::Tool(kind) => {
                stack.durability.is_some_and(|uses| uses > 0)
                    && items
                        .def(stack.item)
                        .and_then(|def| def.tool)
                        .is_some_and(|tool| tool.kind == kind)
            },
        }
    }

    /// A specific tool and its kind can occupy the same recipe cell.
    fn overlaps(self, other: Self, items: &ItemRegistry) -> bool {
        match (self, other) {
            (Self::Tool(kind), Self::Item(id))
            | (Self::Item(id), Self::Tool(kind)) => items
                .def(id)
                .and_then(|def| def.tool)
                .is_some_and(|tool| tool.kind == kind),
            _ => self == other,
        }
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
    /// Assign each occupied slot its exact consumption or tool-wear cost.
    pub(crate) fn costs(
        &self,
        items: &ItemRegistry,
        grid: &RecipeGrid<'_>,
    ) -> Option<[Option<Ingredient>; 9]> {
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
                // Reserve exact IDs first so a wildcard cannot steal a required tool.
                let exact =
                    inputs.iter().filter(|i| matches!(i, Ingredient::Item(_)));
                let tools =
                    inputs.iter().filter(|i| matches!(i, Ingredient::Tool(_)));
                for &input in exact.chain(tools) {
                    let (i, _) = occupied.clone().find(|&(i, stack)| {
                        costs.get(i) == Some(&None)
                            && input.accepts(stack, items)
                    })?;
                    *costs.get_mut(i)? = Some(input);
                }
            },
        }
        Some(costs)
    }

    /// Compare translated rectangles positionally, or multisets if either ignores positions.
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
                    (Some(a), Some(b)) => a.overlaps(*b, items),
                    _ => a == b,
                });
        }
        let inputs = |shape: &Self| match shape {
            Self::Shaped { cells, .. } => {
                cells.iter().flatten().copied().collect()
            },
            Self::Shapeless(inputs) => inputs.clone(),
        };
        let mut left = inputs(self);
        let mut right = inputs(other);
        if left.len() != right.len() {
            return false;
        }
        // Pair identical concrete items before spending wildcards. Remaining
        // concrete tools require a wildcard, and each kind is disjoint.
        left.sort_by_key(|input| matches!(input, Ingredient::Tool(_)));
        for input in left {
            let Some(index) =
                right.iter().position(|item| *item == input).or_else(|| {
                    right.iter().position(|item| input.overlaps(*item, items))
                })
            else {
                return false;
            };
            right.swap_remove(index);
        }
        true
    }
}
