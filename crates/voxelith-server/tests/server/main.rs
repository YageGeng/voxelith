//! End-to-end checks over the same local transport as single-player.
mod edits;
// Exercise seasonal publication, streaming and persistence over the real transport.
mod environment;
mod harness;
// Exercise v5 over the same client transport as existing edit tests.
mod inventory;
// Exercise the authoritative drop lifecycle over the local transport.
mod items;
mod movement;
mod persistence;
mod session;
mod streaming;
