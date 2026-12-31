//! Guides, the values in their texts, and the pages that make themselves.
use std::{fs, path::Path, sync::LazyLock};

use serde_json::{Value, json};
use tempfile::TempDir;
use voxelith_core::{
    BlockDef, BlockId, BlockRegistry, Charring, Content, ContentError, Deeds,
    Feat, FireContent, Gear, GuideText, GuideWriter, Hearth, Ingredient,
    ItemId, Page, Process, RecipeInput, Smithing, Smoulder, Step, ToolKind,
    Translations, Way, Ways, Yield,
};

use crate::Fixtures;

/// The shipped pack with all of its texts.
struct Base {
    content: Content,
    lang: Translations,
}

impl Base {
    /// Load everything that the handbook reads.
    fn load() -> Self {
        static LANG: LazyLock<Translations> = LazyLock::new(|| {
            Translations::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
                .expect("shipped texts")
        });
        Self {
            content: Fixtures::bundled(),
            lang: LANG.clone(),
        }
    }

    /// Load any other packs in the same way.
    fn of(root: &Path) -> Result<Self, ContentError> {
        Ok(Self {
            content: Content::load(root)?,
            lang: Translations::load(root)?,
        })
    }

    /// Fill in all guides, with the names of the actions in place of keys.
    fn write(&self, locale: &str) -> Result<Vec<GuideText>, ContentError> {
        let key =
            |action: &str| (action != "unknown").then(|| format!("<{action}>"));
        GuideWriter::builder()
            .content(&self.content)
            .lang(&self.lang)
            .locale(locale)
            .hour_seconds(120.)
            .winter_days(27.)
            .key(&key)
            .start(&Self::start)
            .build()
            .write()
    }

    /// Stand in for the calendar, which belongs to a crate above this one.
    fn start(season: &str) -> Option<[u32; 2]> {
        match season {
            "late-summer" => Some([8, 4]),
            "spring" => Some([5, 7]),
            _ => None,
        }
    }

    /// What a text may say in numbers of its own: where nothing starts or ends, how a time
    /// or a date is written, how cells of the crafting grid lie, and loose advice.
    const PLAIN: [&str; 22] = [
        "At 0 ",
        "降到 0",
        "0 °C",
        ":00",
        "{} 1. ",
        "{} 1 日",
        "2×2",
        "3×3",
        "5×5",
        "Generation 1:",
        "第 1 代",
        "a dozen seeds",
        "one or two harvests",
        "one or two portions",
        "six months later",
        "half a day",
        "过半天",
        "the two kinds",
        "三种养分",
        "三种各有多少",
        "两种原料",
        "四种食材",
    ];

    /// Leave of one line whatever could be a number of the game that somebody typed in: no
    /// placeholders, no number of a step, and nothing of [`Self::PLAIN`].
    fn typed(line: &str) -> String {
        let mut rest = line;
        let mut text = String::new();
        while let Some((before, after)) = rest.split_once('{') {
            text.push_str(before);
            text.push_str("{}");
            rest = after.split_once('}').map_or("", |(_, after)| after);
        }
        text.push_str(rest);
        let step = text.split_once(". ").filter(|(number, _)| {
            number.chars().all(|digit| digit.is_ascii_digit())
        });
        let text = step.map_or(text.as_str(), |(_, text)| text).to_owned();
        Self::PLAIN
            .iter()
            .fold(text, |text, plain| text.replace(plain, " "))
    }

    /// Tell whether a line has a digit, or a number in words with a unit after it. A number
    /// without a unit only counts cells, hands or pages.
    fn has_number(line: &str) -> bool {
        const NUMBERS: [&str; 13] = [
            "two", "three", "four", "five", "six", "seven", "eight", "nine",
            "ten", "twelve", "dozen", "hundred", "half",
        ];
        const UNITS: [&str; 18] = [
            "kinds",
            "groups",
            "seconds",
            "minutes",
            "hour",
            "hours",
            "day",
            "days",
            "months",
            "health",
            "stars",
            "seeds",
            "portions",
            "layers",
            "animals",
            "crops",
            "generations",
            "times",
        ];
        const COUNTS: &str = "两二三四五六七八九十百半";
        const MEASURES: [&str; 14] = [
            "种", "类", "秒", "天", "小时", "分钟", "点", "代", "层", "颗",
            "倍", "成", "粒", "个月",
        ];
        let text = Self::typed(line).to_lowercase();
        let words = text.split(|it: char| !it.is_alphanumeric());
        let words: Vec<_> = words
            .filter(|word| !["", "a", "an", "more", "of"].contains(word))
            .collect();
        let spelled = words.windows(2).any(|pair| {
            matches!(pair, [number, unit]
                if NUMBERS.contains(number) && UNITS.contains(unit))
        });
        let mut counted = text.split(|it| COUNTS.contains(it)).skip(1);
        let counted = counted.any(|after| {
            let after = after.trim_start();
            MEASURES.iter().any(|measure| after.starts_with(measure))
        });
        spelled || counted || text.contains(|it: char| it.is_ascii_digit())
    }

    /// Look up an item of the base pack.
    fn item(&self, code: &str) -> ItemId {
        let id = self.content.items.id(&format!("base:{code}"));
        id.expect(code)
    }

    /// Name the page that opens for a block.
    fn page(&self, block: &str) -> Option<String> {
        let id = self.content.blocks.id(&format!("base:{block}"));
        let id = id.expect(block);
        let content = &self.content;
        Some(match content.handbook.page(id, content)? {
            Page::Item(item) => content.items.def(item)?.code.clone(),
            Page::Guide(at) => {
                format!("guide {}", content.handbook.guides.get(at)?.code)
            },
        })
    }
}

/// A small pack with a rock that a guide explains.
struct Pack(TempDir);

impl Pack {
    /// Write one guide and its texts in both languages of the game.
    fn new() -> Self {
        let pack = Self(Fixtures::crafting());
        pack.guide(json!({}));
        pack.text("Dig {andesite} with {axe.uses} blows");
        pack
    }

    /// Replace some fields of the only guide.
    fn guide(&self, changes: Value) {
        let mut guide = json!({
            "code": "rocks", "order": 1, "icon": "axe",
            "about": ["andesite", "axe"],
        });
        let fields = guide.as_object_mut().expect("guide");
        fields.extend(changes.as_object().expect("fields").clone());
        Fixtures::write(&self.0, "handbook/rocks", guide);
    }

    /// Replace the body of the guide.
    fn text(&self, body: &str) {
        for locale in ["en_us", "zh_cn"] {
            Fixtures::write(
                &self.0,
                &format!("lang/{locale}"),
                json!({
                    "block.test.andesite": "Rock",
                    "item.test.axe": "Axe",
                    "guide.test.rocks.title": "Rocks",
                    "guide.test.rocks.text": body,
                }),
            );
        }
    }

    /// Fill in the guide, or tell what is wrong with it.
    fn write(&self) -> Result<Vec<GuideText>, ContentError> {
        Base::of(self.0.path())?.write("en_us")
    }

    /// List the gaps as one text.
    fn gaps(&self) -> String {
        let base = Base::of(self.0.path()).expect("pack without errors");
        base.content.handbook_gaps(&base.lang).join("\n")
    }
}

/// A commit hook runs this test alone. Whatever it prints is still to be written.
#[test]
fn the_base_pack_has_no_gaps() {
    let Base { content, lang } = Base::load();
    let gaps = content.handbook_gaps(&lang);
    assert!(
        gaps.is_empty(),
        "the handbook in assets/content is not complete:\n{}",
        gaps.join("\n")
    );
}

/// The item pages name the traders, so a name that no language has is a gap as well.
#[test]
fn traders_need_a_name() {
    let root = TempDir::new().unwrap();
    let bundled = Path::new(BlockRegistry::BUNDLED_CONTENT);
    let [lang, head] = ["base/lang", "base/pack.json"];
    fs::create_dir_all(root.path().join(lang)).unwrap();
    fs::copy(bundled.join(head), root.path().join(head)).unwrap();
    for locale in ["zh_cn", "en_us"] {
        let file = format!("{lang}/{locale}.json");
        let texts = fs::read(bundled.join(&file)).unwrap();
        let mut texts: Value = serde_json::from_slice(&texts).unwrap();
        let name = texts.as_object_mut().unwrap().remove("trader.base.ore");
        assert!(name.is_some());
        fs::write(root.path().join(&file), texts.to_string()).unwrap();
    }
    let lang = Translations::load(root.path()).unwrap();
    let gaps = Base::load().content.handbook_gaps(&lang);
    assert_eq!(gaps.len(), 2, "{gaps:?}");
    assert!(gaps.iter().all(|gap| gap.contains("trader.base.ore")));
}

/// Every shipped text takes its numbers and names from the rules, in both languages.
#[test]
fn shipped_guides_are_filled_in() {
    let base = Base::load();
    let find = |texts: &[GuideText], title: &str| {
        let guide = texts.iter().find(|text| text.title == title).unwrap();
        let body = guide.body.iter().map(|part| part.text.as_str());
        body.collect::<Vec<_>>().join("\n")
    };
    let [zh, en] = ["zh_cn", "en_us"].map(|code| base.write(code).unwrap());
    for texts in [&zh, &en] {
        assert_eq!(texts.len(), 90);
        for text in texts {
            assert!(!text.title.is_empty() && text.body.len() > 3);
            for part in &text.body {
                assert!(!part.text.contains(['{', '}', '#']), "{}", part.text);
            }
        }
    }
    assert!(find(&zh, "野外的食物").contains("5 月到 6 月成熟"));
    assert!(find(&en, "Food in the Wild").contains("from May to June"));
    let tanning = find(&zh, "制革");
    for fact in [
        "每 5 升水放一份石灰粉",
        "一张要 2 升。封桶，等 20 小时",
        "先泡弱单宁，3 天",
        "再泡强单宁，4.5 天",
        "封 12 天，一步就成皮革",
    ] {
        assert!(tanning.contains(fact), "{fact}: {tanning}");
    }
    assert!(
        find(&en, "Brewing, Cheese and Curing")
            .contains("2 salt into every 5 liters")
    );
    assert!(find(&zh, "坑窑").contains("先盖 8 份干草，再盖 8 根树枝"));
    assert!(find(&en, "Pit Kiln").contains("after 8 hours"));
    assert!(find(&en, "Pit Kiln").contains("press [<use>]"));
    for (title, facts) in [
        (
            "水车和引水渠",
            &[
                "最多 3 kW",
                "这样只有 1.5 kW",
                "湖面要有 64 格以上",
                "有 110%。夏天枯水，只剩 75%",
            ][..],
        ),
        (
            "螺旋泵",
            &[
                "合成 2 节螺旋泵",
                "最多 8 节",
                "每一节要 0.25 kW",
                "还能撑 30 秒",
            ],
        ),
        ("压榨机和机械风箱", &["每 2 份榨 1 升", "5 天就是果酒"]),
        (
            "铁轴和铁齿轮",
            &["撑得住 12000 N·m，木轴只有 6000", "得 4 根铁轴"],
        ),
        ("漏斗和溜槽", &["最多 16 段"]),
        (
            "照看作坊",
            &[
                "过 12 天就干了",
                "损耗从 1% 变成 4%",
                "一份够用 8 个",
                "八面帆从 4 kW 降到 3 kW",
                "就只剩 2.4 kW",
                "最多只传 1500 N·m",
                "2 根旧皮带加一根麻线，能修回 2 根好的",
                "从 3 kW 降到 1.8 kW",
            ],
        ),
    ] {
        let page = find(&zh, title);
        for fact in facts {
            assert!(page.contains(fact), "{fact}: {page}");
        }
    }
    // One bowl costs far less than any large piece of pottery.
    assert!(find(&zh, "陶锅和餐食").contains("用 5 块黏土捏一叠生碗"));
    assert!(find(&zh, "密封陶罐").contains("腐烂速度是 0.1 倍"));
    assert!(find(&zh, "密封陶罐").contains("最慢到 0.05 倍"));
    assert!(find(&zh, "地窖").contains("每一边最多 32 格"));
    // The way to mend a shirt takes less cloth than a new one.
    assert!(find(&zh, "冷和衣物").contains("上衣要 4 块亚麻布，保暖 2 °C"));
    let textiles = find(&zh, "纺织");
    for fact in [
        "按住 [<use>] 3 秒。一次得 2–4 份羊毛",
        "一般的羊 9 天长回来",
        "1 份羊毛纺 2 个毛线，要 3 秒",
        "4 个毛线织一块毛布",
        "4 块毛布和 1 个毛线，保暖 7 °C",
        "多保暖 8 °C",
        "得 4 块",
    ] {
        assert!(textiles.contains(fact), "{fact}: {textiles}");
    }
    let textiles = find(&en, "Spinning and Weaving");
    assert!(textiles.contains("aim at a grown sheep and hold [<use>] for 3"));
    assert!(find(&zh, "第一次打猎").contains("矛投中一次 5 点"));
    assert!(find(&zh, "陷阱").contains("篮子只困得住 12 小时"));
    assert!(find(&en, "Butchering and Raw Meat").contains("50% of the time"));
    // The first page is the one that opens without a target.
    let [first, camp] = [&zh[0], &zh[1]];
    assert_eq!([first, camp].map(|text| text.goals.len()), [5, 5]);
    assert!(find(&zh, "淘洗").contains("每段 3.75 秒，用掉 1 点饱食度"));
    assert!(find(&en, "Panning").contains("Gold Nugget 0.1%"));
    assert!(find(&zh, "锻打").contains("耐久多 50%，干活快 10%"));
    assert!(find(&zh, "锻打").contains("铜在 542 °C 以上才打得动"));
    assert!(find(&en, "Forging").contains("one piece, or 4 horseshoes"));
    assert!(find(&zh, &camp.title).contains("铜矿石要用铜镐才挖得动"));
    assert!(find(&zh, "水渠").contains("沿着渠最远流 48 格"));
    assert!(find(&zh, "养殖").contains("平时也只在 16 格以内走动"));
    assert!(find(&zh, "养殖").contains("受惊时会跑出去"));
    // A head gives back less than an ingot, and a copper trough holds more than a wooden one.
    let tools = find(&zh, "铜工具");
    assert!(tools.contains("敲成 20 份铜碎块"));
    assert!(tools.contains("一个铜头或者装了木柄的工具只敲得出 14 份"));
    let feeding = find(&zh, "草料和冬天");
    assert!(feeding.contains("木食槽的一层，干草或秸秆是 8 份"));
    assert!(feeding.contains("铜食槽的一层分别是 16 份和 16 份"));
    assert!(find(&en, "Copper Tools").contains("a row of 3 blocks"));
    assert!(find(&zh, "建材").contains("得 4 块"));
    assert!(find(&zh, "草料和冬天").contains("一只羊要 54 份"));
    assert!(find(&zh, "繁殖和驯化").contains("牛 14 天"));
    assert!(find(&en, "Armor and Shields").contains("20% of the rest"));
    let armor = find(&zh, "护甲和盾");
    assert!(armor.contains("先减 1 点，再少 30%，能挨 160 下"));
    assert!(armor.contains("走路慢 5%，也饿得快 5%"));
    let bronze = find(&zh, "青铜");
    for fact in [
        "铜 88–92%，锡 8–12%",
        "铜 50–70%，锌 20–30%，铋 10–20%",
        "一锭 铜粒 18、锡粒 2；两锭 铜粒 36、锡粒 4；三锭 铜粒 54、锡粒 6",
        "十锭 铜粒 180、锡粒 20",
        "一锭 铜粒 14、锌粒 4、铋粒 2",
        "一锭 铜粒 16、银粒 2、金粒 2",
        "一坩埚放 23 粒铜、2 粒锡，黑青铜放 21 粒铜、2 粒银、2 粒金",
        "重熔只要 850°C",
    ] {
        assert!(bronze.contains(fact), "{fact}: {bronze}");
    }
    let mending = find(&en, "Repairs and Scrap");
    assert!(mending.contains("Tools take 5 bits, shears 3 and metal armor 20"));
    assert!(mending.contains("less each time") && mending.contains("5% of"));
    assert!(mending.contains("A tool gives 14 bits"));
    assert!(mending.contains("A copper anvil gives 7 ingots"));
    // These follow the rules themselves, and no pack can change them.
    assert!(mending.contains("which is 25% of the metal in a new one"));
    assert!(mending.contains("You get 70% of the metal back"));
    assert!(armor.contains("就少 25%，最多算 3 级"));
    assert!(armor.contains("至少掉 0.5 点"));
}

/// The smallest crucible decides, wherever it stands among the others. What fits into it fits
/// into all of them.
#[test]
fn the_smallest_crucible_counts() {
    let text = |content: Content| {
        let lang = Base::load().lang;
        let guides = Base { content, lang }.write("zh_cn").unwrap();
        let bronze = guides.into_iter().find(|it| it.title == "青铜");
        let body = bronze.expect("青铜").body.into_iter();
        body.map(|it| it.text).collect::<Vec<_>>()
    };
    let usual = text(Fixtures::bundled());
    // One of them comes before the shipped one, and the other one after it.
    for code in ["a-vat", "z-vat"] {
        let vat = json!({"code": code, "texture": "item/crucible",
                         "crucible": 1000});
        let change = [(&*format!("items/{code}"), "", vat)];
        let content = Fixtures::shipped_with(&change).unwrap();
        assert_eq!(text(content), usual, "{code}");
    }
}

/// The table follows the size of the crucible, and tells nothing where no whole piece fits.
#[test]
fn tables_fit_any_crucible() {
    for (room, ten) in [
        (200, Some("十锭 铜粒 180、锡粒 20")),
        (1000, Some("十锭 铜粒 184、锡粒 16")),
        (65535, Some("十锭 铜粒 184、锡粒 16")),
        // A single nugget is left over from crucibles that hold 39.
        (199, None),
    ] {
        let change = [("items/crucible", "crucible", json!(room))];
        let base = Base {
            content: Fixtures::shipped_with(&change).unwrap(),
            ..Base::load()
        };
        match (base.write("zh_cn"), ten) {
            (Ok(texts), Some(ten)) => {
                let mut bodies = texts.iter().flat_map(|it| &it.body);
                assert!(bodies.any(|it| it.text.contains(ten)), "{room}");
                let mut bodies = texts.iter().flat_map(|it| &it.body);
                let ingots = format!("够 {} 块锭", room / 100);
                assert!(bodies.any(|it| it.text.contains(&ingots)), "{room}");
            },
            (Err(error), None) => {
                assert!(error.to_string().contains("batch."), "{error}");
            },
            (found, _) => panic!("{room}: {:?}", found.err()),
        }
    }
}

/// The handbook never tells to put something into a crucible that spoils the bronze.
#[test]
fn guides_name_no_blend_that_fails() {
    // Two of twenty nuggets are more tin than this, and no other number comes closer.
    let shares = json!({"copper-ingot": [91, 92], "tin-ingot": [8, 9]});
    for change in [
        ("metals/tin-bronze", "alloy", shares),
        // The table counts pieces, which only works as long as they are of one size.
        ("metals/copper", "smelts.copper-nugget", json!(10)),
    ] {
        let base = Base {
            content: Fixtures::shipped_with(&[change]).unwrap(),
            ..Base::load()
        };
        let error = base.write("zh_cn").unwrap_err().to_string();
        assert!(error.contains("tin-bronze-ingot.batch.1."), "{error}");
    }
}

/// A number that somebody types into a text is wrong as soon as the rule changes.
#[test]
fn shipped_guides_type_no_numbers() {
    for wrong in [
        "They wait for 6 seconds.",
        "3. Wait 20 °C",
        "Nine kinds of animals",
        "six more crops",
        "half an hour",
        "野外有九种动物",
        "约两天后",
        "{a} 到 7:00",
    ] {
        assert!(Base::has_number(wrong), "{wrong}");
    }
    for right in ["2. Put {a.b} on both sides", "两只手都空着", "At 0 you die"]
    {
        assert!(!Base::has_number(right), "{right}");
    }
    let Base { content, lang } = Base::load();
    let mut plain = Vec::from(Base::PLAIN);
    let mut typed = Vec::new();
    for locale in ["en_us", "zh_cn"] {
        for guide in &content.handbook.guides {
            let goals =
                guide.goals.iter().map(|it| format!("goal.{}", it.code));
            let stores =
                guide.table.iter().map(|it| format!("store.{}", it.code));
            let names =
                goals.chain(stores).chain(["title".into(), "text".into()]);
            for key in names.map(|name| guide.key(&name)) {
                let text = lang.get(locale, &key).expect(&key);
                for line in text.lines() {
                    if Base::has_number(line) {
                        typed.push(format!("{locale} {key}: {line}"));
                    }
                }
                // Only what the texts still need may stay on the list.
                let text = text.split('{').fold(String::new(), |all, part| {
                    let part = part.split_once('}').map_or(part, |it| it.1);
                    all + "{}" + part
                });
                plain.retain(|it| !text.contains(it));
            }
        }
    }
    assert!(plain.is_empty(), "no longer in any text: {plain:?}");
    assert!(typed.is_empty(), "{}", typed.join("\n"));
}

/// The feed for a winter follows the length of the months in this world.
#[test]
fn winters_are_as_long_as_in_the_world() {
    let Base { content, lang } = Base::load();
    let key = |_: &str| Some(String::new());
    for (days, sheep) in [(27., "54"), (9., "18"), (90., "180")] {
        let guides = GuideWriter::builder()
            .content(&content)
            .lang(&lang)
            .locale("en_us")
            .hour_seconds(120.)
            .winter_days(days)
            .key(&key)
            .start(&Base::start)
            .build()
            .write()
            .unwrap();
        let mut body = guides.iter().flat_map(|guide| &guide.body);
        let need = format!(
            "Winter has {days} days. In that time a sheep needs {sheep} "
        );
        assert!(body.any(|it| it.text.contains(&need)), "{need}");
    }
}

/// A text can use names, properties, amounts and rules, and nothing else.
#[test]
fn values_come_from_the_rules() {
    let pack = Pack::new();
    let write = |body: &str| {
        pack.text(body);
        let guides = pack.write()?;
        Ok::<_, ContentError>(guides[0].body.clone())
    };
    let body = write("{test:axe} {axe.uses} {farm.reach} [{key.use}]");
    assert_eq!(body.unwrap()[0].text, "Axe 5 3 [<use>]");
    let body = write("# Rocks\n\nDig {andesite}").unwrap();
    let parts: Vec<_> =
        body.iter().map(|p| (p.heading, p.text.as_str())).collect();
    assert_eq!(parts, [(true, "Rocks"), (false, "Dig Rock")]);
    for wrong in [
        "{granite}",
        "{axe.satiety}",
        "{axe.andesite}",
        "{andesite.uses}",
        "{fire.colour}",
        "{kiln.hours}",
        // This pack has no fires.
        "{fire.cook}",
        "{oven.cook}",
        "{pot.hours}",
        "{brine.hours}",
        "{key.unknown}",
        "{}",
        "{axe",
    ] {
        let message = write(wrong).unwrap_err().to_string();
        assert!(
            message.starts_with(
                "test/lang/en_us.json at guide.test.rocks.text: unknown value"
            ),
            "{message}"
        );
    }
}

/// A guide with a wrong reference never loads, and the message names the field.
#[test]
fn wrong_references_are_rejected() {
    let pack = Pack::new();
    pack.write().unwrap();
    for (change, field, word) in [
        (json!({"icon": "spade"}), "icon", "test:spade"),
        (json!({"image": "clay"}), "image", "missing texture clay"),
        (
            json!({"table": [{"code": "rock", "container": "andesite"}]}),
            "table[0].container",
            "test:andesite stores nothing",
        ),
        (json!({"about": ["axe", "sand"]}), "about[1]", "test:sand"),
        (json!({"about": [{"tag": "x"}]}), "about[0].tag", "tag x"),
        (
            json!({"goals": [{"code": "a"}]}),
            "goals[0]",
            "obtain or feat",
        ),
        (
            json!({"goals": [{"code": "a", "obtain": ["spade"]}]}),
            "goals[0].obtain[0]",
            "test:spade",
        ),
    ] {
        pack.guide(change);
        Fixtures::rejected(&pack.0, "handbook/rocks", field, &[word]);
    }
    pack.guide(json!({"image": "rock"}));
    pack.write().unwrap();
    let guide = json!({"code": "rocks", "order": 2, "icon": "axe"});
    Fixtures::write(&pack.0, "handbook/stones", guide);
    Fixtures::rejected(&pack.0, "handbook/stones", "code", &["duplicate"]);
}

/// New items, missing texts and texts without a guide are all listed by name.
#[test]
fn gaps_name_the_item_and_the_file() {
    let pack = Pack::new();
    let first = pack.gaps();
    // The rock lies around, but nobody can make the axe.
    assert_eq!(first.lines().count(), 1, "{first}");
    assert!(first.contains("the item test:axe cannot be obtained"));
    Fixtures::change(&pack.0, "items/axe", "tags", json!(["creative"]));
    assert_eq!(pack.gaps(), "");
    Fixtures::write_block(
        &pack.0,
        "sand",
        json!({"tags": ["creative"], "solid": true, "textures": {"all": "rock"},
            "drops": [{"item": "andesite", "count": [1, 1], "chance": 1.0}]}),
    );
    pack.guide(json!({"goals": [{"code": "dig", "obtain": ["andesite"]}]}));
    Fixtures::change(&pack.0, "lang/en_us", "guide.test.old.title", "Old");
    Fixtures::change(&pack.0, "items/axe", "tags", json!([]));
    let recipe = json!({"ingredients": ["andesite"],
        "output": {"item": "sand", "count": 1}});
    Fixtures::write(&pack.0, "recipes/sand", recipe);
    let gaps = pack.gaps();
    for expected in [
        "no guide mentions the item test:sand: add it to \"about\" in one of \
         test/handbook/*.json",
        "the item test:sand has the tag \"creative\", but survival players can \
         get it",
        "the text guide.test.rocks.goal.dig is missing: add it to \
         test/lang/en_us.json",
        "the text guide.test.rocks.goal.dig is missing: add it to \
         test/lang/zh_cn.json",
        "the text block.test.sand is missing",
        "no guide uses the text guide.test.old.title: remove it from \
         test/lang/en_us.json",
    ] {
        assert!(gaps.contains(expected), "{expected}\n---\n{gaps}");
    }
}

/// Every look of a block opens the page that a player would expect.
#[test]
fn any_block_leads_to_its_page() {
    let base = Base::load();
    for (block, page) in [
        ("granite", "base:granite"),
        ("clay-soil-grass", "base:clay-soil-grass"),
        (
            "berry-bush-strawberry-ripe",
            "base:berry-bush-strawberry-ripe",
        ),
        // Another facing, another set of joined sides and either half.
        ("door-east", "base:door"),
        ("door-open-west", "base:door"),
        ("door-open-upper-south", "base:door"),
        ("door-upper", "base:door"),
        ("hay-bed-head-east", "base:hay-bed"),
        ("fence-gate-open", "base:fence-gate"),
        // Without an item a guide explains the block, if there is one.
        ("cattail-cut", "guide base:food"),
        ("kiln-lit", "guide base:kiln"),
        ("kiln-grass", "guide base:kiln"),
        ("clay-lump", "guide base:clayforming"),
        ("stone-blank", "guide base:knapping"),
        ("reed-cut", "guide base:baskets"),
        ("cactus", "guide base:misc"),
        ("dead-bush", "guide base:food"),
        ("cracked-vessel-ore", "guide base:ruins"),
        ("skeleton-west", "guide base:ruins"),
        ("stalactite-tip", "guide base:caves"),
        // Otherwise it is worth what it drops, also when the drop is in the other half.
        ("fire-pit-lit", "base:fire-pit"),
        ("grass-double-upper", "base:dry-grass"),
        ("cattail-upper", "base:reed"),
        ("reed-lower", "base:reed"),
        ("branch-oak", "base:log-oak"),
    ] {
        assert_eq!(base.page(block).as_deref(), Some(page), "{block}");
    }
    // Nothing in the shipped pack leaves a player without an answer.
    let content = &base.content;
    for (id, def) in content.blocks.iter().skip(1) {
        let page = content.handbook.page(id, content);
        assert!(page.is_some(), "{}", def.code);
    }
}

/// A rod whose junk has no chance is no source of any.
#[test]
fn impossible_junk_has_no_page() {
    let rod = "items/fishing-rod";
    let change = [(rod, "angling.junk.chance", json!(0))];
    for (content, found) in [
        (Fixtures::bundled(), true),
        (Fixtures::shipped_with(&change).unwrap(), false),
    ] {
        let stick = content.items.id("base:stick").unwrap();
        let ways = Ways::from(&content);
        let junk = ways
            .sources(stick)
            .any(|way| matches!(way.step, Step::Junk { .. }));
        assert_eq!(junk, found);
    }
}

/// Every nugget leads back to the ground that it is washed out of. Old vessels and loose
/// stones hold some of them as well.
#[test]
fn panning_is_explained_step_by_step() {
    let base = Base::load();
    let ways = Ways::from(&base.content);
    let one = |code| Ingredient::Item(base.item(code));
    let from = |code: &str| -> Vec<_> {
        let ways = ways.sources(base.item(code));
        let washed = ways.filter(|way| {
            // A hammer gets them out of ore as well.
            let crushed = way.inputs.iter().flatten().any(|it| {
                matches!(it.item, Ingredient::Tool(ToolKind::Hammer, _))
            });
            !crushed
                && !matches!(way.step, Step::Loot { .. } | Step::Mine { .. })
        });
        washed
            .map(|way| {
                let inputs = way.inputs.iter().flatten().map(|it| it.item);
                (way.step.clone(), inputs.collect::<Vec<_>>())
            })
            .collect()
    };
    let river = ["wooden-pan-gravel", "wooden-pan-sand"];
    for (code, chance) in [("copper-nugget", 0.1), ("gold-nugget", 0.001)] {
        let washed = river.map(|pan| (Step::Pan { chance }, vec![one(pan)]));
        let mut found = from(code);
        // Ingots and moulds only give back what went into them.
        found.retain(|(step, _)| matches!(step, Step::Pan { .. }));
        assert_eq!(found, washed, "{code}");
    }
    let pan = base.content.items.def(base.item("wooden-pan")).unwrap();
    let loads = pan.pan.as_ref().unwrap().loads.iter();
    let sand = loads.filter(|it| it.1 == base.item("wooden-pan-sand"));
    let sand: Vec<_> = sand
        .map(|&(raw, _)| {
            let inputs = vec![one("wooden-pan"), Ingredient::Item(raw)];
            (Step::Load, inputs)
        })
        .collect();
    assert!(sand.len() >= 2);
    assert_eq!(from("wooden-pan-sand"), sand);
}

/// The ways repeat what the packs say about mining, crafting, firing and growing.
#[test]
fn ways_follow_the_rules() {
    let base = Base::load();
    let ways = Ways::from(&base.content);
    let sources = |code| ways.sources(base.item(code)).collect::<Vec<_>>();
    let uses = |code| ways.uses(base.item(code)).collect::<Vec<_>>();
    // Grass that gives one and grass that gives two, both only to a knife, bales, and crops
    // that died, for which a hand is enough. An old vessel may hold some as well.
    let mut grass = sources("dry-grass");
    assert_eq!(grass.len(), 5);
    let vessel = grass.pop().unwrap();
    assert!(matches!(vessel.step, Step::Loot { .. }));
    assert_eq!(vessel.output, Some((base.item("dry-grass"), 4..=8)));
    let knife = Ingredient::Tool(ToolKind::Knife, 0);
    let dead = base.content.blocks.id("base:crop-dead").unwrap();
    for way in grass
        .iter()
        .filter(|way| way.step != Step::Craft && *way.blocks != [dead])
    {
        assert_eq!(way.inputs[0].unwrap().item, knife);
        assert!(way.blocks.len() > 1);
    }
    // What the player has made is no source of itself.
    for code in ["chest", "planks", "door", "fire-pit", "storage-vessel"] {
        let mined = sources(code)
            .iter()
            .any(|way| matches!(way.step, Step::Mine { .. }));
        assert!(!mined, "{code}");
    }
    let [dome, fired] = sources("storage-vessel")[..] else {
        panic!("expected only the two kilns");
    };
    let any = Step::Kiln {
        hours: 10.,
        degrees: 0,
    };
    assert_eq!((&dome.step, dome.inputs.len()), (&any, 1));
    assert_eq!(fired.step, Step::Fire { hours: 8. });
    let counts = fired.inputs.iter().flatten().map(|input| input.count);
    assert_eq!(counts.collect::<Vec<_>>(), [1, 8, 8, 4]);
    // The amount of clay is what really leaves the hand.
    let [molded] = sources("storage-vessel-raw")[..] else {
        panic!("expected only clay");
    };
    assert_eq!(molded.inputs[0].unwrap().count, 24);
    let [picked] = sources("strawberry")[..] else {
        panic!("expected only the bush");
    };
    assert_eq!(picked.step, Step::Pick { months: 5..=6 });
    assert_eq!(picked.output, Some((base.item("strawberry"), 2..=4)));
    assert!(sources("torch").iter().all(|way| way.step == Step::Light));
    // Whoever looks at a workplace of iron finds the work there.
    for (code, wanted) in [
        ("bloomery", Step::Smelt { hours: 10. }),
        ("bloomery-chimney", Step::Smelt { hours: 10. }),
        ("helve-hammer", Step::Beat),
        ("tin-bronze-anvil", Step::Refine),
        ("iron-anvil", Step::Refine),
    ] {
        let used = uses(code).iter().any(|way| way.step == wanted);
        assert!(used, "{code}");
    }
    // A vegetable goes over the fire, or into the three meals that begin with one.
    let [roast, bake, meals @ ..] = &uses("bolete")[..] else {
        panic!("expected both fires first");
    };
    let cook = |hearth, hours| Step::Cook { hearth, hours };
    assert_eq!(roast.step, cook(Hearth::Pit, 0.25));
    assert_eq!(bake.step, cook(Hearth::Oven, 0.5));
    assert_eq!(meals.len(), 3);
    assert!(
        meals
            .iter()
            .all(|way| matches!(way.step, Step::Stew { .. }))
    );
    // Dough only bakes. A crock comes back from the pickles, which is no way to get one.
    let steps = |ways: Vec<&Way>| -> Vec<Step> {
        ways.iter().map(|way| way.step.clone()).collect()
    };
    let hearths = [cook(Hearth::Pit, 0.25), cook(Hearth::Oven, 0.5)];
    assert_eq!(steps(sources("roasted-potato")), hearths);
    let trader = "base:farm".to_owned();
    let price = 5..=7;
    let bread = [cook(Hearth::Oven, 0.5), Step::Buy { trader, price }];
    assert_eq!(steps(sources("bread")), bread);
    assert!(!steps(sources("crock")).contains(&Step::Craft));
    let pickles = base.item("pickles");
    assert!(
        uses("crock")
            .iter()
            .any(|way| way.outputs().any(|it| it == pickles))
    );
    // What stands in the world tells what it is there for.
    for code in ["quern", "oil-press", "salt-pan", "compost-bin", "oven"] {
        assert!(!uses(code).is_empty(), "{code}");
    }
    let burnt = |step: &Step| {
        [
            matches!(step, Step::Reduce { .. }),
            matches!(step, Step::Stew { .. }),
            matches!(step, Step::Light),
            matches!(step, Step::Ash { .. }),
        ]
    };
    for (code, expected) in [
        ("fire-pit", [true; 4]),
        ("oven", [false, false, true, true]),
    ] {
        let found = steps(uses(code))
            .iter()
            .map(burnt)
            .fold([false; 4], |a, b| std::array::from_fn(|i| a[i] || b[i]));
        assert_eq!(found, expected, "{code}");
    }
    let days = [10., 14.];
    assert_eq!(uses("strawberry-cutting")[0].step, Step::Plant { days });
    // A block that only creative mode has still tells what comes out of it.
    assert!(sources("granite").is_empty());
    assert_eq!(uses("granite")[0].output.clone().unwrap().1, 2..=4);
    // A pickaxe is good for rocks, and a log for planks and for the kiln.
    assert!(!uses("stone-pickaxe").is_empty());
    let steps: Vec<_> = uses("log-oak").iter().map(|way| &way.step).collect();
    assert!(steps.contains(&&Step::Craft));
    assert!(steps.contains(&&Step::Fire { hours: 8. }));
    // Whatever takes part in forging tells so, and a piece in work goes back on the anvil.
    let smithing = &base.content.smithing;
    let shapes = smithing.of(base.item("copper-ingot")).count();
    // The softest anvil that people cast is good for five metals, a hammer as well.
    let soft = |it: &&Smithing| {
        let metal = base.content.metals.get(it.metal).unwrap();
        metal.anvil <= 2
    };
    let all = smithing.all().iter().filter(soft).count() + 5;
    for (code, step, count) in [
        ("copper-ingot", Step::Forge, shapes + 1),
        ("copper-anvil", Step::Forge, all),
        ("copper-hammer", Step::Forge, all),
        ("stone-hammer", Step::Forge, 0),
        ("copper-billet", Step::Forge, 0),
        ("copper-anvil", Step::Reforge, 5),
        ("copper-hammer", Step::Reforge, 5),
        ("copper-billet", Step::Reforge, 1),
        ("stone-hammer", Step::Reforge, 0),
    ] {
        let found = uses(code).iter().filter(|way| way.step == step).count();
        assert_eq!(found, count, "{code} {step:?}");
    }
    // Both tools tell what they make of the ground.
    for (tool, made) in [
        (
            "stone-hoe",
            &[
                "farmland-high",
                "farmland-low",
                "farmland-medium",
                "farmland-poor",
            ][..],
        ),
        ("stone-hammer", &["rammed-earth"][..]),
    ] {
        let [way] = uses(tool)[..] else {
            panic!("expected one use of {tool}");
        };
        assert_eq!(way.step, Step::Change);
        let blocks = way.blocks.iter().map(|&id| {
            let code = &base.content.blocks.def(id).unwrap().code;
            code.trim_start_matches("base:")
        });
        let mut blocks: Vec<_> = blocks.collect();
        blocks.sort_unstable();
        assert_eq!(blocks, made);
    }
}

/// Whoever does what the page of an item says gets that item.
#[test]
fn sources_keep_their_word() {
    let Base { content, .. } = Base::load();
    let Content { blocks, items, .. } = &content;
    let ways = Ways::from(&content);
    for (id, item) in items.iter() {
        for way in ways.sources(id) {
            let code = &item.code;
            let (output, count) = way.output.as_ref().expect(code);
            assert!(way.outputs().any(|made| made == id), "{code}: {way:?}");
            let inputs: Vec<_> = way.inputs.iter().flatten().collect();
            let block = |id: &BlockId| blocks.def(*id).expect(code);
            let input = || {
                let Some(Ingredient::Item(item)) =
                    inputs.first().map(|input| input.item)
                else {
                    panic!("{code}: expected an item in {way:?}");
                };
                items.def(item).expect(code)
            };
            let only = |input: &RecipeInput| match input.item {
                Ingredient::Item(item) => item,
                _ => panic!("{code}: expected items in {way:?}"),
            };
            let kept = match &way.step {
                Step::Mine { chance, faster, .. } => {
                    let needed = inputs.iter().map(|input| match input.item {
                        Ingredient::Tool(tool, _) => tool,
                        other => panic!("{code}: {other:?} is no tool"),
                    });
                    let needed: Vec<_> = needed.collect();
                    // What the page advises, and bare hands if it does not mind them.
                    let mut hands: Vec<_> = needed
                        .iter()
                        .chain(faster)
                        .copied()
                        .map(Some)
                        .collect();
                    hands.extend(needed.is_empty().then_some(None));
                    way.blocks.iter().map(block).all(|def| {
                        hands.iter().all(|&hand| {
                            let reaches =
                                def.mining.tier == 0 || def.mining.tool == hand;
                            reaches
                                && def.mining.drops.iter().any(|entry| {
                                    entry.item == id
                                        && entry.count == *count
                                        && entry.chance.to_bits()
                                            == chance.to_bits()
                                        && entry.applies(hand)
                                })
                        })
                    })
                },
                Step::Buy { trader, .. } | Step::Sell { trader } => {
                    let mut all = content.traders.iter();
                    let trader = all.find(|it| it.code == *trader);
                    let trader = trader.expect(code);
                    let given = *inputs[0];
                    let sells = matches!(way.step, Step::Buy { .. });
                    let wares =
                        if sells { &trader.sells } else { &trader.buys };
                    wares.all.iter().any(|ware| {
                        let coins = Ingredient::Item(trader.coin);
                        let goods = Ingredient::Item(ware.item);
                        if sells {
                            ware.item == id
                                && *count == (ware.count..=ware.count)
                                && (given.item, given.count)
                                    == (coins, ware.price)
                                && matches!(
                                    &way.step,
                                    Step::Buy { price, .. } if *price
                                        == (ware.haggled(0.)..=ware.haggled(1.))
                                )
                        } else {
                            id == trader.coin
                                && *count
                                    == (ware.haggled(0.)..=ware.haggled(1.))
                                && (given.item, given.count)
                                    == (goods, ware.count)
                        }
                    })
                },
                Step::Loot { chance } => {
                    let loot = block(&way.blocks[0]).mining.loot.as_ref();
                    let mut all = loot.expect(code).entries.iter();
                    *chance > 0.
                        && *chance <= 1.
                        && all.any(|it| it.item == id && it.count == *count)
                },
                Step::Pick { months } => way.blocks.iter().all(|ripe| {
                    let berry = block(ripe).berry().expect(code);
                    berry.ripe == *ripe
                        && berry.fruit == id
                        && berry.months == *months
                        && berry.count == *count
                }),
                Step::Craft => content.recipes.all().iter().any(|recipe| {
                    recipe.output == (*output, *count.start())
                        && recipe.byproduct.as_slice() == way.also
                        && recipe
                            .shape
                            .inputs()
                            .eq(inputs.iter().copied().copied())
                }),
                Step::Work(work) => {
                    let blank = input().placed().expect(code);
                    let pattern = content.patterns.get(blank, id).expect(code);
                    pattern.work == *work && pattern.cost() == inputs[0].count
                },
                Step::Smelt { hours } => {
                    let fire = content.fire.expect(code);
                    let furnace = fire.bloomery.expect(code);
                    let [ore, coal] = [0, 1].map(|at| only(inputs[at]));
                    let (metal, bloom) =
                        content.metals.blooming(ore).expect(code);
                    let coal =
                        items.def(coal).and_then(|it| it.coal).expect(code);
                    bloom == id
                        && inputs[0].count == metal.charge()
                        && coal.embers.burns >= furnace.needs
                        && hours.to_bits() == furnace.hours.to_bits()
                },
                Step::Bake { hours } => {
                    let fire = content.fire.expect(code);
                    let furnace = fire.retort.expect(code);
                    let charge = furnace.charge(only(inputs[0])).expect(code);
                    let carbon = inputs.get(1).map_or(0, |it| it.count);
                    charge.output == (id, *count.start())
                        && charge.input.1 == inputs[0].count
                        && charge.carbon == carbon
                        && hours.to_bits() == charge.hours.to_bits()
                },
                Step::Refine | Step::Beat => {
                    let source = only(inputs[0]);
                    let shape = content.smithing.get(source, id);
                    let metal = content.metals.get(id);
                    // Nobody has to choose a plate for a helve hammer.
                    let flat = shape.is_some_and(|it| it.helve)
                        && way.step == Step::Beat;
                    (flat || metal.is_some_and(|it| it.is_bloom(source)))
                        && !way.blocks.is_empty()
                },
                Step::Kiln { hours, degrees } => {
                    let dome = content.fire.unwrap().dome.expect(code);
                    let raw = input().block.expect(code);
                    let (fired, needs) = block(&raw).fires().expect(code);
                    let drops = &block(&fired).mining.drops;
                    let apart = drops
                        .iter()
                        .any(|it| it.item == id && it.count == *count);
                    (item.block == Some(fired) || apart)
                        && *degrees == needs
                        && dome.hours.to_bits() == hours.to_bits()
                },
                Step::Forge => content.metals.all().iter().any(|metal| {
                    let shapes = content.smithing.of(metal.ingot);
                    let made = shapes.map(|it| (it.output, it.count));
                    let mut made = made.chain(metal.billet.map(|it| (it, 1)));
                    let anvil = way.blocks.iter().map(block);
                    let anvil = anvil.map(BlockDef::anvil);
                    made.any(|it| it == (*output, *count.start()))
                        && inputs[0].item == Ingredient::Item(metal.ingot)
                        && inputs[1].item
                            == Ingredient::Tool(ToolKind::Hammer, metal.anvil)
                        && !way.blocks.is_empty()
                        && anvil.min() >= Some(Some(metal.anvil))
                        && way.also.iter().all(|(it, _)| *it == metal.bits)
                }),
                // Nothing comes of it before the last blow, or before the water.
                Step::Reforge | Step::Coat => false,
                Step::Fire { hours } => {
                    let raw = input().block.expect(code);
                    let fired =
                        block(&raw).craft.as_ref().and_then(|it| it.fires_into);
                    let fired = fired.expect(code);
                    let kiln = content.kiln.as_ref().expect(code);
                    // Several bowls lie in one block.
                    let drops = &block(&fired).mining.drops;
                    let apart = drops
                        .iter()
                        .any(|it| it.item == id && it.count == *count);
                    (item.block == Some(fired) || apart)
                        && kiln.hours.to_bits() == hours.to_bits()
                        && kiln.stages.len() + 1 == inputs.len()
                },
                Step::Char { hours } => {
                    let fire = content.fire.expect(code);
                    let charring = fire.charring.expect(code);
                    let yields = Smoulder::builder().logs(Charring::FULL);
                    let tenths = (hours * 36_000.).to_string();
                    let pile = yields.charred(tenths.parse().unwrap());
                    let [most, _] = pile.piles(4).build().yields();
                    charring.charcoal == id && *count.end() == most
                },
                Step::Melt { .. } => false,
                Step::Alloy { shares } => {
                    content.metals.all().iter().any(|metal| {
                        metal.alloy == *shares && metal.ingot == *output
                    })
                },
                Step::Cast { units } => {
                    let mould = inputs[1].item;
                    content.castings.all().iter().any(|casting| {
                        let mould_item = &block(&casting.mould).code;
                        items.id(mould_item).map(Ingredient::Item)
                            == Some(mould)
                            && casting.units == *units
                            && casting.outputs.iter().any(|it| it.1 == id)
                    })
                },
                Step::Spill => {
                    // Each mould gives back as much as it takes.
                    let mould = inputs[1].item;
                    let casting = content.castings.all().iter().find(|it| {
                        let def = &block(&it.mould).code;
                        items.id(def).map(Ingredient::Item) == Some(mould)
                    });
                    let units = casting.expect(code).units;
                    content.metals.all().iter().any(|metal| {
                        metal.bits == id && *count == (1..=metal.bits_in(units))
                    })
                },
                Step::Cook { hearth, hours } => {
                    let fire = content.fire.expect(code);
                    let cooks = fire.def(*hearth).expect(code).cook_hours;
                    hearth.product(input()) == Some(id)
                        && cooks.to_bits() == hours.to_bits()
                },
                Step::Fish(size) => matches!(input().gear(),
                    Some(Gear::Rod(rod)) if rod.catch(*size) == id),
                Step::Junk { chance } => {
                    let Some(Gear::Rod(rod)) = input().gear() else {
                        panic!("{code}: {way:?}");
                    };
                    rod.junk.items.iter().any(|&(it, _)| it == id)
                        && (0. ..=rod.junk.chance).contains(chance)
                },
                Step::Load => {
                    let Some(Ingredient::Item(raw)) =
                        inputs.get(1).map(|input| input.item)
                    else {
                        panic!("{code}: {way:?}");
                    };
                    let pan = input().pan.as_ref().expect(code);
                    pan.filled(raw) == Some(id)
                },
                Step::Pan { chance } => {
                    let load = input().panful.as_ref().expect(code);
                    load.chance(id) == Some(*chance)
                },
                Step::Shear(animal) => {
                    let def = content.animals.def(*animal).expect(code);
                    let kept = def.husbandry.as_ref().expect(code);
                    kept.wool.is_some_and(|it| {
                        let [least, most] = it.count;
                        let output = way.output.as_ref().expect(code);
                        *output == (it.item, least..=most) && it.item == id
                    })
                },
                Step::Milk(animal) | Step::Lay(animal) => {
                    let def = content.animals.def(*animal).expect(code);
                    let kept = def.husbandry.as_ref().expect(code);
                    let milk = kept.milk.map(|it| it.filled);
                    let egg = kept.laying.map(|it| it.item);
                    [milk, egg].contains(&Some(id))
                },
                Step::Mill { seconds } => {
                    let machine = content.power.machine(way.blocks[0]);
                    let machine = machine.expect(code);
                    let mut all =
                        content.processing.at(machine.station().expect(code));
                    let source = match inputs[0].item {
                        Ingredient::Item(item) => Some(item),
                        _ => None,
                    };
                    // Each piece of a group that it crushes gives something else.
                    let fits = |it: &&Process| {
                        let group = it.input.filter(|_| it.crushes);
                        machine.does(it)
                            && (it.input == Some(*inputs[0])
                                || group.zip(source).is_some_and(
                                    |(group, item)| {
                                        group.item.matches(item, input())
                                    },
                                ))
                    };
                    let process = all.find(fits).expect(code);
                    let mut made = process.made_of(source, items);
                    let batch = process.duration.as_secs_f32()
                        / machine.speed(machine.rated_rpm);
                    (seconds - batch).abs() < 1e-4
                        && made.any(|it| {
                            // The first product counts for itself, and names all others.
                            let first = way.output.as_ref().map(|it| it.0);
                            let main = first == Some(id);
                            it.0 == id
                                && (!main || it.1 == *count.start())
                                && (main || way.also.contains(&it))
                        })
                },
                Step::Process { seconds, days } => {
                    let wanted = *inputs[0];
                    let mut all = content.processing.all().iter();
                    let source = match wanted.item {
                        Ingredient::Item(item) => Some(item),
                        _ => None,
                    };
                    let fits = |it: &&Process| {
                        let group = it.input.filter(|_| it.crushes);
                        let own =
                            source.and_then(|id| Some((id, items.def(id)?)));
                        it.input == Some(wanted)
                            || group.zip(own).is_some_and(
                                |(group, (id, def))| {
                                    group.item.matches(id, def)
                                },
                            )
                    };
                    let process =
                        all.find(|it| it.station == way.blocks[0] && fits(it));
                    let process = process.expect(code);
                    let then = process.becomes.and_then(|b| block(&b).timed());
                    let mut all = content.processing.all().iter();
                    let taken = then.and_then(|then| {
                        all.find(|it| it.station == then.into)
                    });
                    let last = taken.map_or(&[][..], |it| &it.outputs);
                    let made = process.made_of(source, items);
                    let made = last.iter().copied().chain(made);
                    process.duration.as_secs_f32().to_bits()
                        == seconds.to_bits()
                        && then.map(|then| then.days) == *days
                        && made.eq([(*output, *count.start())]
                            .into_iter()
                            .chain(way.also.iter().copied()))
                },
                Step::Steep { hours } => {
                    content.steeping.all().iter().any(|steep| {
                        let (liquid, liters) = steep.liquid;
                        let liquid = RecipeInput {
                            item: Ingredient::Item(liquid),
                            count: liters,
                        };
                        steep.output == (*output, *count.start())
                            && steep.hours.to_bits() == hours.to_bits()
                            && [Some(liquid), steep.goods]
                                .into_iter()
                                .flatten()
                                .eq(inputs.iter().copied().copied())
                    })
                },
                Step::Pour | Step::Draw => {
                    let vessel = only(inputs[0]);
                    let mut vessels = content.liquids.all().iter();
                    vessels.any(|it| match way.step {
                        Step::Pour => {
                            it.full == vessel
                                && (it.liquid, it.liters)
                                    == (*output, *count.start())
                                && (id == it.liquid || id == it.empty)
                        },
                        _ => {
                            it.empty == vessel
                                && it.full == id
                                && inputs[1].count == it.liters
                                && inputs[1].item == Ingredient::Item(it.liquid)
                        },
                    })
                },
                Step::Fill if content.liquids.full(id).is_some() => {
                    let vessel = content.liquids.full(id).expect(code);
                    vessel.source.is_some() && vessel.empty == only(inputs[0])
                },
                Step::Fill | Step::Reduce { .. } => {
                    let fire = FireContent::try_from(&content).expect(code);
                    let pot = fire.pot.expect(code);
                    let brine = pot.brine.expect(code);
                    match way.step {
                        Step::Fill => id == pot.filled || id == brine.pot,
                        _ if inputs.len() == 1 => id == brine.salt,
                        _ => {
                            let Ingredient::Item(raw) = inputs[1].item else {
                                panic!("{code}: {way:?}");
                            };
                            let raw = items.def(raw).expect(code);
                            raw.heat.boils_into == Some(id)
                        },
                    }
                },
                Step::Ash { .. } => {
                    let fire = FireContent::try_from(&content).expect(code);
                    fire.ash.item == Some(id)
                },
                Step::Stew {
                    base,
                    extras,
                    seasonings,
                } => {
                    let bowl = item.food.map(|food| food.rots_into);
                    let bowl = bowl.map(|bowl| Ingredient::Item(bowl).into());
                    content.meals.all().iter().any(|meal| {
                        let needs = meal
                            .requires
                            .map(|item| Ingredient::Item(item).into());
                        meal.output == id
                            && (meal.base, &meal.extras) == (*base, extras)
                            && meal.seasonings == *seasonings
                            && inputs
                                .iter()
                                .skip(1)
                                .copied()
                                .copied()
                                .eq(needs.into_iter().chain(bowl))
                    })
                },
                Step::Ladle { portions } => {
                    let vessel = way.inputs.last().copied().flatten();
                    let Some(Ingredient::Item(vessel)) =
                        vessel.map(|input| input.item)
                    else {
                        panic!("{code}: expected a vessel in {way:?}");
                    };
                    let held = items.def(vessel).and_then(|def| def.holds);
                    let mut meals = content.meals.all().iter();
                    let kept = meals.any(|meal| meal.preserve == Some(id));
                    held.is_some_and(|held| {
                        (kept || held.meal == id) && held.portions == *portions
                    })
                },
                Step::Light | Step::BurnOut { .. } => {
                    let fire = FireContent::try_from(&content).expect(code);
                    match way.step {
                        Step::BurnOut { hours } => fire
                            .lamps()
                            .any(|it| (it.spent_item, it.hours) == (id, hours)),
                        _ => id == fire.torch.item,
                    }
                },
                Step::Butcher(animal) => {
                    let yields = &content.animals.def(*animal).unwrap().yields;
                    let count = &way.output.as_ref().unwrap().1;
                    let same = |it: &Yield| (it.item, it.range());
                    yields.iter().any(|it| same(it) == (id, count.clone()))
                },
                // Plants name no item, because a bush is none.
                Step::Plant { .. } | Step::Sow { .. } => false,
                // The new block stays in the world.
                Step::Change => false,
                Step::Fray { days } => {
                    let old = inputs[0].item;
                    content.straps.fraying().any(|(item, wears, worn)| {
                        old == Ingredient::Item(item)
                            && (wears, worn) == (*days, id)
                    })
                },
                Step::Rot => inputs.iter().all(|input| {
                    let Ingredient::Item(food) = input.item else {
                        return false;
                    };
                    let food = items.def(food).and_then(|def| def.food);
                    food.is_some_and(|food| food.rots_into == id)
                }),
            };
            assert!(kept, "{code}: {way:?}");
        }
    }
}

/// A server without some blocks only costs the guides that write about them.
#[test]
fn guides_fail_one_by_one() {
    let mut base = Base::load();
    let whole = base.write("en_us").unwrap();
    let kept = |code: &&String| !code.starts_with("base:hay-bed");
    let [blocks, items] =
        [base.content.blocks.codes(), base.content.items.codes()].map(
            |codes| codes.iter().filter(kept).cloned().collect::<Vec<_>>(),
        );
    base.content = base.content.reordered(&blocks, &items).unwrap();
    let failure = base.write("en_us").unwrap_err().to_string();
    assert!(failure.contains("guide.base.shelter.text"), "{failure}");
    let key = |action: &str| Some(format!("<{action}>"));
    let writer = GuideWriter::builder()
        .content(&base.content)
        .lang(&base.lang)
        .locale("en_us")
        .hour_seconds(120.)
        .winter_days(27.)
        .key(&key)
        .start(&Base::start)
        .build();
    let left: Vec<_> = writer.each().collect();
    assert_eq!(left.len(), whole.len());
    let guides = &base.content.handbook.guides;
    for ((guide, text), whole) in guides.iter().zip(left).zip(whole) {
        match text {
            Ok(text) => assert_eq!(text.title, whole.title),
            Err(_) => assert_eq!(guide.code, "base:shelter"),
        }
    }
}

/// The same pages come out of any order of IDs that a server asks for.
#[test]
fn a_server_may_number_everything_differently() {
    let base = Base::load();
    let [codes, order] = Fixtures::turned(&base.content);
    let other = Base {
        content: base.content.reordered(&codes, &order).unwrap(),
        lang: base.lang.clone(),
    };
    assert_ne!(other.item("stone"), base.item("chest"));
    for block in ["kiln-lit", "door-open-west", "cattail-upper", "granite"] {
        assert_eq!(other.page(block), base.page(block));
    }
    let [here, there] = [&base, &other].map(|base| {
        let ways = Ways::from(&base.content);
        let count = |code: &String| {
            let id = base.content.items.id(code).unwrap();
            [ways.sources(id).count(), ways.uses(id).count()]
        };
        order.iter().map(count).collect::<Vec<_>>()
    });
    assert_eq!(here, there);
}

/// Goals ask for everything on their list, but for any one item of a group.
#[test]
fn goals_follow_the_deeds() {
    let base = Base::load();
    let guides = &base.content.handbook.guides;
    let mut deeds = Deeds::default();
    let met = |deeds: &Deeds| {
        let goals = guides.iter().flat_map(|guide| &guide.goals);
        let met = goals.filter(|goal| goal.is_met(deeds));
        met.map(|goal| goal.code.clone()).collect::<Vec<_>>()
    };
    assert!(met(&deeds).is_empty());
    for (code, expected) in [
        ("base:stone-knife", vec![]),
        ("base:stone-axe", vec!["tools"]),
        ("base:roasted-cattail-root", vec!["tools", "cook"]),
        ("base:stone-pickaxe", vec!["tools", "cook"]),
        ("base:stone-shovel", vec!["tools", "cook", "tools"]),
    ] {
        deeds.items.insert(code.into());
        assert_eq!(met(&deeds), expected, "{code}");
    }
    deeds.items.clear();
    for (feat, goal) in [
        (Feat::Fire, "fire"),
        (Feat::Roof, "roof"),
        (Feat::Sleep, "sleep"),
        (Feat::Preserve, "store"),
        (Feat::Meal, "meal"),
        (Feat::Cellar, "cellar"),
        (Feat::Dress, "dress"),
        (Feat::Pan, "wash"),
        (Feat::Mark, "mark"),
    ] {
        deeds.feats = [feat].into();
        assert_eq!(met(&deeds), [goal]);
    }
}

/// The table follows the rules for spoilage, and a store shows nothing for what it refuses.
#[test]
fn food_is_compared_by_its_stores() {
    let base = Base::load();
    let writer = GuideWriter::builder()
        .content(&base.content)
        .lang(&base.lang)
        .locale("en_us")
        .hour_seconds(60.)
        .winter_days(1.)
        .key(&|_| Some(String::new()))
        .start(&|_| Some([1, 1]))
        .build();
    let texts = writer.write().unwrap();
    let tables: Vec<_> =
        texts.iter().filter(|text| !text.table.is_empty()).collect();
    let [guide] = tables[..] else {
        panic!("one guide has a table");
    };
    let row = |name: &str| {
        let row = guide.table.iter().find(|row| row[0] == name);
        row.unwrap_or_else(|| panic!("no {name}"))[1..].join(" ")
    };
    assert_eq!(guide.table[0].len(), 9);
    // A day takes 720 satiety here.
    assert_eq!(row("Carrot"), "100 7.2 8.9 7 — 14 28 56");
    // Grain only counts from the pot, and is the only food here for a granary.
    assert_eq!(row("Grain"), "120 6 11 25 33 50 100 200");
    assert!(row("Dough").starts_with("— — — "), "{}", row("Dough"));
    assert_eq!(row("Stew"), "— — — 5 — 10 20 40");
    // Neither a seal nor a cellar goes below the slowest rate.
    assert_eq!(row("Sealed Crock"), "— — — 50 — 100 100 100");
}

/// The guides tell the times of the fires in the packs, whatever these are.
#[test]
fn guides_follow_the_file_of_the_fires() {
    let times = [
        ("fuel_hours", 201),
        ("pit.cook_hours", 202),
        ("oven.cook_hours", 203),
        ("oven.preheat_hours", 204),
        ("ash.hours", 205),
        ("torch.hours", 206),
        ("pot.hours", 207),
        ("pot.portion_hours", 208),
        ("pot.brine.hours", 209),
    ];
    let changes =
        times.map(|(field, hours)| ("hearths/fire", field, json!(hours)));
    let content = Fixtures::shipped_with(&changes).unwrap();
    let base = Base {
        content,
        ..Base::load()
    };
    for locale in ["en_us", "zh_cn"] {
        let guides = base.write(locale).unwrap();
        for (field, hours) in times {
            // One more portion takes so little that the guide counts minutes.
            let minutes = field == "pot.portion_hours";
            let shown = if minutes { hours * 60 } else { hours }.to_string();
            let mut texts = guides.iter().flat_map(|guide| &guide.body);
            assert!(
                texts.any(|it| it.text.contains(&shown)),
                "{field} in {locale}"
            );
        }
    }
}

/// No chance looks like never or like always unless it is.
#[test]
fn chances_are_told_apart_from_certainty() {
    for (chance, text) in [
        (1., "100"),
        (0.9999, "99.99"),
        (0.995, "99.5"),
        (0.6147, "61"),
        (0.1, "10"),
        (0.002, "0.2"),
        (0.0001, "0.01"),
    ] {
        assert_eq!(GuideWriter::chance(chance), text);
    }
}

/// The page of a nugget only names what somebody can break with the tools of this pack, and
/// a better pickaxe opens the rest.
#[test]
fn ore_waits_for_a_better_pickaxe() {
    let mined = |content: &Content, item: &str| -> Vec<String> {
        let id = content.items.id(&format!("base:{item}")).unwrap();
        let ways = Ways::from(content);
        let mined = ways
            .sources(id)
            .filter(|way| matches!(way.step, Step::Mine { .. }));
        let blocks = mined.flat_map(|way| way.blocks.clone());
        blocks
            .map(|id| content.blocks.def(id).unwrap().code.clone())
            .collect()
    };
    let worse = [
        ("items/copper-pickaxe", "tool.tier", json!(1)),
        ("items/bronze-pickaxe", "tool.tier", json!(1)),
        ("items/bronze-pickaxe", "variants.poor", json!({})),
        ("items/iron-pickaxe", "tool.tier", json!(1)),
        ("items/steel-pickaxe", "tool.tier", json!(1)),
    ];
    let worse = Fixtures::shipped_with(&worse).unwrap();
    assert!(mined(&worse, "chunk-malachite-poor").is_empty());
    // Two looks of the vein, and the stones above it.
    assert_eq!(mined(&worse, "quartz-shard").len(), 3);
    let shipped = Fixtures::bundled();
    // Two rocks hold it, with crystals and without.
    assert_eq!(mined(&shipped, "chunk-malachite-poor").len(), 4);
    // Iron is harder than copper and silver, but not than bronze.
    assert_eq!(mined(&shipped, "chunk-hematite-poor").len(), 4);
    // Only the coal near the ground waits for no iron.
    assert_eq!(mined(&shipped, "anthracite").len(), 24);
    let soft = [
        ("items/bronze-pickaxe", "tool.tier", json!(2)),
        ("items/iron-pickaxe", "tool.tier", json!(2)),
        ("items/steel-pickaxe", "tool.tier", json!(2)),
    ];
    let soft = Fixtures::shipped_with(&soft).unwrap();
    assert!(mined(&soft, "chunk-hematite-poor").is_empty());
    for nugget in ["copper-nugget", "iron-nugget"] {
        let stones = mined(&shipped, nugget);
        let loose = stones.iter().all(|code| code.contains("-stones-"));
        assert!(loose && stones.len() == 2, "{stones:?}");
    }
}
