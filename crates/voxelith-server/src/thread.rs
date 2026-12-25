use std::{
    sync::mpsc::{self, RecvTimeoutError, Sender},
    thread::{self, JoinHandle},
    time::Instant,
};

use bevy::ecs::system::RunSystemOnce;
use voxelith_protocol::LocalEndpoint;

use crate::{
    ServerConfig, ServerError, ServerPlugin, playlog::Playlog, save::SaveQueue,
};

/// Own the single-player worker without moving Bevy's non-Send App across threads.
pub struct ServerHandle {
    // Joining the worker reports the result of the final save.
    stop: Sender<()>,
    worker: JoinHandle<Result<(), ServerError>>,
}

impl ServerHandle {
    /// Wait for startup so invalid saves are reported directly to the client.
    pub fn spawn(
        config: ServerConfig,
        transport: LocalEndpoint,
    ) -> Result<Self, ServerError> {
        let (started, ready) = mpsc::channel();
        let (stop, requests) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("voxelith-server".into())
            .spawn(move || {
                let mut app = config.build_app(transport)?;
                app.finish();
                app.cleanup();
                tracing::info!("server started");
                let _ = started.send(());
                // Account for update time and wake immediately on shutdown or handle drop.
                loop {
                    let tick = Instant::now();
                    app.update();
                    match requests.recv_timeout(
                        ServerPlugin::TICK.saturating_sub(tick.elapsed()),
                    ) {
                        Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
                        Err(RecvTimeoutError::Timeout) => {},
                    }
                }
                // The notes end with the session, whatever becomes of the save.
                if let Err(err) =
                    app.world_mut().run_system_once(Playlog::finish)
                {
                    tracing::warn!("cannot finish the playlogs: {err}");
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
        let handle = Self { stop, worker };
        if ready.recv().is_err() {
            handle.join()?;
            return Err(ServerError::World(
                "server stopped during startup".into(),
            ));
        }
        Ok(handle)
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
