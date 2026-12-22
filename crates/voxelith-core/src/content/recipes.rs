//! Validate and normalize recipe data before any gameplay code sees it.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{
    Deserialize, Deserializer,
    de::{Error, MapAccess, Visitor},
};
use typed_builder::TypedBuilder;

use super::{
    ContentError, ItemDef, ItemId, ItemRegistry, PackLoader, TagId, ToolKind,
};
use crate::ItemStack;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ingredient {
    Item(ItemId),
    /// Consume one item from any stack in the declared group.
    Tag(TagId),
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
    Tag(String),
    Tool(ToolKind),
}

// Read one key explicitly to preserve nested serde errors and reject mixed predicates.
#[derive(Deserialize)]
#[serde(field_identifier, rename_all = "lowercase")]
enum IngredientKey {
    Tag,
    Tool,
}

// An untagged enum discards nested errors, including the offending tool key.
struct IngredientVisitor;

impl<'de> Visitor<'de> for IngredientVisitor {
    type Value = IngredientFile;

    /// List the supported ingredient forms for invalid JSON values.
    fn expecting(
        &self,
        formatter: &mut std::fmt::Formatter<'_>,
    ) -> std::fmt::Result {
        formatter.write_str("an item code, a tag object or a tool object")
    }

    /// Defer code resolution until the originating pack is available.
    fn visit_str<E>(self, code: &str) -> Result<Self::Value, E> {
        Ok(IngredientFile::Item(code.to_owned()))
    }

    /// Decode directly from the tracked map to preserve nested error paths.
    fn visit_map<A: MapAccess<'de>>(
        self,
        mut map: A,
    ) -> Result<Self::Value, A::Error> {
        let input = match map.next_key()? {
            Some(IngredientKey::Tag) => IngredientFile::Tag(map.next_value()?),
            Some(IngredientKey::Tool) => {
                IngredientFile::Tool(map.next_value()?)
            },
            None => return Err(A::Error::custom("expected a tag or tool")),
        };
        if map.next_key::<IngredientKey>()?.is_some() {
            return Err(A::Error::custom("expected exactly one tag or tool"));
        }
        Ok(input)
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
                // Tag IDs and tool kinds are local predicates, independent of wire order.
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

    /// Resolve item and tag names while retaining tier-independent tool predicates.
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
            IngredientFile::Tag(name) => {
                self.items.tag(&name).map(Ingredient::Tag).ok_or_else(|| {
                    ContentError::invalid(
                        self.file,
                        format!("{path}.tag"),
                        format!("unknown tag {name}"),
                    )
                })
            },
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
    /// Share the same membership rules between recipe validation and live crafting.
    fn matches(self, id: ItemId, def: &ItemDef) -> bool {
        match self {
            Self::Item(item) => id == item,
            Self::Tag(tag) => def.tags.contains(&tag),
            Self::Tool(kind) => def.tool.is_some_and(|tool| tool.kind == kind),
        }
    }

    /// Only tool predicates charge wear and therefore require a usable tool.
    fn accepts(self, stack: ItemStack, items: &ItemRegistry) -> bool {
        stack.count > 0
            && (!matches!(self, Self::Tool(_))
                || stack.durability.is_some_and(|uses| uses > 0))
            && items
                .def(stack.item)
                .is_some_and(|def| self.matches(stack.item, def))
    }

    /// Distinct tags can intersect each other or a tool kind through a common item.
    fn overlaps(self, other: Self, items: &ItemRegistry) -> bool {
        match (self, other) {
            (Self::Item(id), input) | (input, Self::Item(id)) => {
                items.def(id).is_some_and(|def| input.matches(id, def))
            },
            (Self::Tool(a), Self::Tool(b)) => a == b,
            _ => items.iter().any(|(id, def)| {
                self.matches(id, def) && other.matches(id, def)
            }),
        }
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
                // Later matches can displace earlier ones. Assign tools first
                // so materials retain first choice when both can use a slot.
                let tools =
                    inputs.iter().filter(|i| matches!(i, Ingredient::Tool(_)));
                let materials =
                    inputs.iter().filter(|i| !matches!(i, Ingredient::Tool(_)));
                let accepts = |input: Ingredient, slot: &Option<ItemStack>| {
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
        let left = inputs(self);
        let right = inputs(other);
        if left.len() != right.len() {
            return false;
        }
        // As in live crafting, overlapping groups rule out a greedy pairing.
        let mut matched = [None; 9];
        left.into_iter().all(|input| {
            input.assign(&right, &mut matched, &mut 0, &|a, b| {
                a.overlaps(*b, items)
            })
        })
    }
}
