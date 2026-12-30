//! Let players write on signs.
use bevy::prelude::*;
use voxelith_core::{BlockDef, Furniture, SignText};
use voxelith_protocol::WriteSign;

use crate::reports::Why;
use crate::{
    Edits,
    budget::{Request, Requests},
};

impl Edits<'_, '_> {
    /// Replace texts in the order of their arrival, so the last writer in a tick wins.
    ///
    /// Text beyond the limits never gets here, because [`SignText`] checks what it reads.
    pub(crate) fn write_sign(
        mut edits: Edits<'_, '_>,
        mut requests: Requests<'_, '_, WriteSign>,
    ) {
        for Request {
            player, message, ..
        } in requests.read()
        {
            if let Err(reason) = edits.inscribe(player, message) {
                let pos = Some(message.pos);
                edits.reports.refuse(player, "text of a sign", pos, reason);
            }
        }
    }

    /// Check one text against the live sign before anything changes.
    fn inscribe(
        &mut self,
        player: Entity,
        WriteSign { pos, text }: &WriteSign,
    ) -> Result<(), Why> {
        let block = self.reach().target(player, *pos)?;
        let def = self.content().blocks.def(block);
        if def.and_then(BlockDef::furniture) != Some(Furniture::Sign) {
            return Err(Why::Rule("not a sign"));
        }
        let old = self.terrain.chunks.sign(*pos);
        if old.map_or("", SignText::as_str) == text.as_str() {
            return Ok(());
        }
        // Players may write private things, so only the length goes into the log.
        let (chars, _) = SignText::size(text.as_str());
        tracing::debug!(
            "{player} wrote {chars} characters on the sign at {pos:?}"
        );
        self.terrain.set_sign(*pos, text.clone());
        Ok(())
    }
}
