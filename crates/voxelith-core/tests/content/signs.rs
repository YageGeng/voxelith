//! What may stand on a sign, and how a chunk keeps it.
use serde_json::json;
use voxelith_core::{
    BlockId, CellNote, Chunk, CodecError, Content, Facing, Furniture,
    LocalIndex, SignText, SignTextError,
};

use super::Fixtures;

impl Fixtures {
    /// Wrap a text that has to fit.
    fn text(text: &str) -> SignText {
        SignText::try_from(text.to_owned()).expect("a text that fits")
    }
}

/// The limits count characters instead of bytes, and messages meet the same limits.
#[test]
fn text_keeps_to_the_limits() {
    let long = "a".repeat(48);
    let chinese = "营".repeat(48);
    let broken = format!("{}\n\n\n", "地".repeat(45));
    for fits in ["", "\n\n\n", "北边 → 黏土 🫐", &long, &chinese, &broken]
    {
        let sent = postcard::to_allocvec(fits).unwrap();
        let received: SignText = postcard::from_bytes(&sent).unwrap();
        assert_eq!(received, Fixtures::text(fits));
        assert_eq!(received.as_str(), fits);
        // Both ends write the plain string.
        assert_eq!(postcard::to_allocvec(&received).unwrap(), sent);
    }
    for (bad, error) in [
        ("a".repeat(49), SignTextError::TooLong),
        ("营".repeat(49), SignTextError::TooLong),
        (format!("{broken}x"), SignTextError::TooLong),
        ("\n\n\n\n".into(), SignTextError::TooManyLines),
        ("a\nb\nc\nd\ne".into(), SignTextError::TooManyLines),
        ("a\tb".into(), SignTextError::Control),
        ("a\r\nb".into(), SignTextError::Control),
        ("\0".into(), SignTextError::Control),
        ("\u{7f}".into(), SignTextError::Control),
        ("\u{85}".into(), SignTextError::Control),
    ] {
        let sent = postcard::to_allocvec(&bad).unwrap();
        postcard::from_bytes::<SignText>(&sent).unwrap_err();
        assert_eq!(SignText::try_from(bad), Err(error));
    }
}

/// Every look of a sign turns its front to whoever places it and lets air and people pass.
#[test]
fn shipped_sign_stands_in_the_way_of_nothing() {
    let content = Fixtures::bundled();
    let sign = content.blocks.id("base:sign").unwrap();
    for facing in Facing::ALL {
        let look = content.blocks.faced(sign, facing).unwrap();
        let def = content.blocks.def(look).unwrap();
        assert_eq!(def.furniture(), Some(Furniture::Sign));
        assert!(def.porous && !def.solid, "{}", def.code);
        assert_eq!(def.facing(), Some(facing));
        assert!(!content.blocks.stops_rain(look));
        let item = content.items.id("base:sign").unwrap();
        let [drop] = &def.mining.drops[..] else {
            panic!("{} drops one thing", def.code);
        };
        assert_eq!((drop.item, &drop.count), (item, &(1..=1)));
    }
}

/// Text survives a save on its own sign only, and goes with the block.
#[test]
fn chunk_keeps_text_with_its_sign() {
    let content = Fixtures::bundled();
    let id = |code: &str| content.blocks.id(code).unwrap();
    let [first, last, stone] =
        [LocalIndex(9), LocalIndex(32767), LocalIndex(7)];
    let mut chunk = Chunk::uniform(BlockId::AIR);
    for (index, code) in [
        (first, "base:sign"),
        (last, "base:sign-west"),
        (stone, "base:granite"),
    ] {
        chunk.set_edited(index, id(code));
        let text = Fixtures::text("黏土\n往北 40 格");
        chunk.notes.insert(index, CellNote::Sign(text));
    }
    let bytes = chunk.to_saved_bytes(&content);
    let mut restored = Chunk::from_saved_bytes(&bytes, &content).unwrap();
    // A pack may turn a sign into something else.
    chunk.notes.remove(&stone);
    assert_eq!(restored.notes, chunk.notes);

    // A new sign in the same cell starts empty, even if it faces the same way.
    restored.set_edited(first, BlockId::AIR);
    restored.set_edited(first, id("base:sign"));
    restored.set_edited(last, id("base:sign"));
    assert!(restored.notes.is_empty());
}

/// A file cannot bring in text that no player could have written.
#[test]
fn saved_text_meets_the_same_limits() {
    let content = Fixtures::bundled();
    let mut chunk = Chunk::uniform(BlockId::AIR);
    let sign = content.blocks.id("base:sign").unwrap();
    chunk.set_edited(LocalIndex(9), sign);
    let written = "a".repeat(48);
    chunk
        .notes
        .insert(LocalIndex(9), CellNote::Sign(Fixtures::text(&written)));
    let bytes = chunk.to_saved_bytes(&content);
    // Only the empty table of the farms follows the text, so one byte of it can change in
    // place.
    let forged = Fixtures::forged(&bytes, |body| {
        let end = body.len() - 1;
        assert_eq!(body[end - 48..end], *written.as_bytes());
        body[end - 1] = b'\t';
    });
    assert!(matches!(
        Chunk::from_saved_bytes(&forged, &content),
        Err(CodecError::Decode(_))
    ));
}

/// A sign in the water keeps its text through a save, also once the water is frozen.
#[test]
fn text_survives_in_water() {
    let dir = Fixtures::waters();
    let board = json!({
        "solid": false, "porous": true,
        "state": {"facing": true, "furniture": "sign"},
        "water": "holds", "support": "below", "textures": {"all": "rock"},
        "shape": {"boxes": [[0, 6, 7, 16, 15, 9]]}
    });
    Fixtures::write_block(&dir, "board", board);
    let ice = json!({
        "solid": true, "buries": true, "textures": {"all": "rock"}
    });
    Fixtures::write_block(&dir, "ice", ice);
    let content = Content::load(dir.path()).expect("a pack with signs");
    let mut chunk = Chunk::uniform(BlockId::AIR);
    for (index, block, inner) in [
        (LocalIndex(3), "test:board", None),
        (LocalIndex(9), "test:water", Some("test:board")),
        (LocalIndex(12), "test:ice", Some("test:board")),
    ] {
        let cell = Fixtures::cell(&content, block, inner);
        assert!(content.blocks.encloses(cell), "{block}");
        chunk.set_edited(index, cell);
        chunk
            .notes
            .insert(index, CellNote::Sign(Fixtures::text(block)));
    }
    let bytes = chunk.to_saved_bytes(&content);
    let restored = Chunk::from_saved_bytes(&bytes, &content).unwrap();
    assert_eq!(restored.notes, chunk.notes);
}
