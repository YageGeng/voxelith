//! End-to-end checks over the same local transport as single-player.
// Exercise timed use and climate aging through the real transport.
mod eating;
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
// Exercise survival over the real local transport.
mod vitals;
