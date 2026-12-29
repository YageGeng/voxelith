use std::{
    sync::mpsc::{self, RecvTimeoutError, Sender},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use bevy::ecs::system::RunSystemOnce;
use voxelith_protocol::LocalEndpoint;

use crate::{
    ServerConfig, ServerError, ServerPlugin, charcoal::Kilns, playlog::Playlog,
    save::SaveQueue,
};

/// Own the single-player worker without moving Bevy's non-Send App across threads.
pub struct ServerHandle {
    // Joining the worker reports the result of the final save.
    stop: Sender<()>,
    worker: JoinHandle<Result<(), ServerError>>,
}

impl ServerHandle {
    /// Start the server without waiting for it, because loading a world takes many frames.
    ///
    /// A world that nobody can open ends the thread, and [`Self::join`] tells why.
    pub fn spawn(
        config: ServerConfig,
        transport: LocalEndpoint,
    ) -> Result<Self, ServerError> {
        let (stop, requests) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("voxelith-server".into())
            .spawn(move || {
                let mut app = config.build_app(transport)?;
                app.finish();
                app.cleanup();
                tracing::info!("server started");
                // Account for update time and wake immediately on shutdown or handle drop.
                // Whoever has already left during the start does not get a single tick.
                let mut rest = Duration::ZERO;
                while let Err(RecvTimeoutError::Timeout) =
                    requests.recv_timeout(rest)
                {
                    let tick = Instant::now();
                    app.update();
                    rest = ServerPlugin::TICK.saturating_sub(tick.elapsed());
                }
                // The notes end with the session, whatever becomes of the save.
                if let Err(err) =
                    app.world_mut().run_system_once(Playlog::finish)
                {
                    tracing::warn!("cannot finish the playlogs: {err}");
                }
                if let Err(err) = app.world_mut().run_system_once(Kilns::settle)
                {
                    tracing::warn!("cannot look at the kilns: {err}");
                }
                // Join background writes before committing the final authoritative state.
                let result =
                    app.world_mut().run_system_once(SaveQueue::flush).map_err(
                        |err| ServerError::World(format!("final save: {err}")),
                    )?;
                drop(app);
                tracing::info!("server stopped");
                result
            })
            .map_err(|err| {
                ServerError::World(format!("server thread: {err}"))
            })?;
        Ok(Self { stop, worker })
    }

    /// Request the final flush without giving up ownership of the running worker.
    pub fn request_stop(&self) {
        // A closed receiver means the worker has already left its update loop.
        let _ = self.stop.send(());
    }

    /// Let the client detect worker exits and panics without blocking the frame.
    pub fn is_finished(&self) -> bool {
        self.worker.is_finished()
    }

    /// Forward startup and final save errors, including unexpected worker exits.
    pub fn join(self) -> Result<(), ServerError> {
        self.worker.join().map_err(|_panic| {
            ServerError::World("server thread panicked".into())
        })?
    }
}
