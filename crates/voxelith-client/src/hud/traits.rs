//! Rate the animal under the crosshair by its traits, for whoever wants to breed it.
use bevy::prelude::*;
use voxelith_core::{Husbandry, Traits};
use voxelith_protocol::AnimalTraits;

use crate::{
    ClientContent,
    i18n::Locale,
    interaction::Aim,
    ui::{Embedded, Shown, UiFont, palette},
};

/// One line for each trait, below the block-name label.
#[derive(Component)]
pub(super) struct TraitPanel {
    full: Handle<Image>,
    empty: Handle<Image>,
}

/// The pieces of the panel that follow the crosshair.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(super) enum TraitPart {
    /// A whole line, by its place in [`TraitPanel::rows`].
    Row(usize),
    Name(usize),
    Star(usize, u8),
    Inbred,
}

impl TraitPanel {
    const ROWS: usize = 5;

    /// Name the traits of an animal with their stars. What it gives has the name of that.
    fn rows(
        rules: Option<&Husbandry>,
        traits: &AnimalTraits,
    ) -> [Option<(&'static str, u8)>; Self::ROWS] {
        let output = rules.and_then(|rules| {
            Some(match (rules.laying, rules.milk, rules.wool) {
                (Some(_), ..) => "trait.eggs",
                (_, Some(_), Some(_)) => "trait.milk_wool",
                (_, Some(_), None) => "trait.milk",
                (_, None, Some(_)) => "trait.wool",
                (None, None, None) => return None,
            })
        });
        [
            output.map(|name| (name, traits.output)),
            Some(("trait.growth", traits.growth)),
            Some(("trait.temper", traits.temper)),
            Some(("trait.hardiness", traits.hardiness)),
            Some(("trait.resistance", traits.resistance)),
        ]
    }

    /// Lay out all lines, which take no room until the crosshair finds an animal.
    pub(super) fn spawn(
        column: &mut ChildSpawnerCommands<'_>,
        font: &UiFont,
        images: &mut Assets<Image>,
    ) {
        let [full, empty] = [
            &include_bytes!("../../../../assets/ui/trait_star.png")[..],
            include_bytes!("../../../../assets/ui/trait_star_empty.png"),
        ]
        .map(|bytes| Embedded(bytes).load(images));
        let star = full.clone();
        let hidden = || Node {
            display: Display::None,
            align_items: AlignItems::Center,
            ..default()
        };
        column
            .spawn((
                Self { full, empty },
                Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: px(2),
                    padding: UiRect::axes(px(14), px(8)),
                    ..hidden()
                },
                BackgroundColor(palette::HUD.with_alpha(0.8)),
            ))
            .with_children(|panel| {
                for row in 0..Self::ROWS {
                    panel.spawn((TraitPart::Row(row), hidden())).with_children(
                        |line| {
                            line.spawn((
                                TraitPart::Name(row),
                                Text::default(),
                                font.at(15.),
                                TextColor(palette::TEXT),
                                Node {
                                    width: px(76),
                                    ..default()
                                },
                            ));
                            for index in 0..Traits::STARS {
                                line.spawn((
                                    TraitPart::Star(row, index),
                                    ImageNode::new(star.clone()),
                                    Node {
                                        width: px(18),
                                        height: px(18),
                                        ..default()
                                    },
                                ));
                            }
                        },
                    );
                }
                panel.spawn((TraitPart::Inbred, hidden())).with_child((
                    TraitPart::Inbred,
                    Text::default(),
                    font.at(15.),
                    TextColor(palette::MUTED),
                ));
            });
    }

    /// Follow the crosshair, and write only what has changed.
    pub(super) fn update(
        (aim, content, locale): (
            Res<'_, Aim>,
            Res<'_, ClientContent>,
            Locale<'_>,
        ),
        panel: Single<'_, '_, (&Self, &mut Node), Without<TraitPart>>,
        mut rows: Query<'_, '_, (&TraitPart, &mut Node), Without<Text>>,
        mut texts: Query<'_, '_, (&TraitPart, &mut Text)>,
        mut stars: Query<'_, '_, (&TraitPart, &mut ImageNode)>,
    ) {
        if !aim.is_changed() && !locale.is_changed() {
            return;
        }
        let shown = Display::shown;
        let seen = match *aim {
            Aim::Animal { sighted, .. } if !sighted.dead => {
                let def = content.0.animals.def(sighted.species);
                def.zip(sighted.traits)
            },
            _ => None,
        };
        let (Self { full, empty }, mut panel) = panel.into_inner();
        let display = shown(seen.is_some());
        if panel.display != display {
            panel.display = display;
        }
        let Some((def, traits)) = seen else { return };
        let lines = Self::rows(def.husbandry.as_ref(), &traits);
        let line = |row: usize| lines.get(row).copied().flatten();
        for (part, mut node) in &mut rows {
            let display = match part {
                TraitPart::Row(row) => shown(line(*row).is_some()),
                TraitPart::Inbred => shown(traits.inbred),
                TraitPart::Name(_) | TraitPart::Star(..) => continue,
            };
            if node.display != display {
                node.display = display;
            }
        }
        for (part, mut text) in &mut texts {
            let key = match part {
                TraitPart::Name(row) => line(*row).map_or("", |it| it.0),
                _ => "trait.inbred",
            };
            if !key.is_empty() {
                text.set_if_neq(Text(locale.text(key).to_owned()));
            }
        }
        for (part, mut image) in &mut stars {
            if let TraitPart::Star(row, index) = *part {
                let lit = line(row).is_some_and(|(_, stars)| index < stars);
                let wanted = if lit { full } else { empty };
                if image.image != *wanted {
                    image.image = wanted.clone();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use voxelith_core::Sex;

    use super::*;
    use crate::{animals::Sighted, hud::selection::SelectionPanel};

    impl TraitPanel {
        /// Read the visible lines, each with the number of its bright stars.
        fn read(app: &mut App) -> Vec<(String, usize)> {
            let world = app.world_mut();
            let mut panels = world.query::<(Entity, &Self, &Node)>();
            let (panel, Self { full, .. }, node) =
                panels.single(world).expect("one panel");
            if node.display == Display::None {
                return Vec::new();
            }
            let full = full.clone();
            let children = |id| world.get::<Children>(id).into_iter().flatten();
            children(panel)
                .filter(|&&row| {
                    let node = world.get::<Node>(row).expect("a line");
                    node.display != Display::None
                })
                .map(|&row| {
                    let texts = children(row);
                    let text = texts.filter_map(|&it| world.get::<Text>(it));
                    let name = text.map(|it| it.0.as_str()).collect();
                    let images = children(row)
                        .filter_map(|&it| world.get::<ImageNode>(it));
                    (name, images.filter(|it| it.image == full).count())
                })
                .collect()
        }
    }

    /// Hens show eggs, cows milk, and sheep wool as well. All others show only the traits that
    /// every animal has.
    #[test]
    fn every_species_shows_what_it_is_good_for() {
        let mut app = SelectionPanel::selection_app();
        app.add_systems(Update, TraitPanel::update);
        app.update();
        assert_eq!(TraitPanel::read(&mut app), []);
        let animals = app.world().resource::<ClientContent>().0.animals.clone();
        let traits = AnimalTraits::builder()
            .output(4)
            .growth(3)
            .temper(1)
            .hardiness(5)
            .resistance(2);
        for (code, output) in [
            ("chicken", Some("产蛋")),
            ("sheep", Some("奶和毛")),
            ("cow", Some("产奶")),
            ("pig", None),
            ("wolf", None),
            ("bear", None),
        ] {
            let inbred = code == "sheep";
            let sighted = Sighted::builder()
                .entity(Entity::PLACEHOLDER)
                .species(animals.id(&format!("base:{code}")).expect(code))
                .grown(true)
                .sex(Sex::Female);
            let own = traits.clone().inbred(inbred).build();
            let sighted = sighted.traits(Some(own));
            let living = sighted.clone().dead(false).build();
            app.insert_resource(Aim::Animal {
                sighted: living,
                near: false,
            });
            app.update();
            let rest = [("生长", 3), ("性情", 1), ("耐寒", 5), ("抗病", 2)];
            let last = inbred.then_some(("近亲所生", 0));
            let expected: Vec<_> = output
                .map(|name| (name, 4))
                .into_iter()
                .chain(rest)
                .chain(last)
                .map(|(name, stars)| (name.to_owned(), stars))
                .collect();
            assert_eq!(TraitPanel::read(&mut app), expected, "{code}");
            // Nobody breeds the dead.
            app.insert_resource(Aim::Animal {
                sighted: sighted.dead(true).build(),
                near: true,
            });
            app.update();
            assert_eq!(TraitPanel::read(&mut app), [], "{code}");
        }
    }
}
