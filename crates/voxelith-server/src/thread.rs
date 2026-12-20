use std::{
    sync::mpsc::{self, RecvTimeoutError, Sender},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use bevy::ecs::system::RunSystemOnce;
use voxelith_protocol::LocalEndpoint;

use crate::{ServerConfig, ServerError, ServerPlugin, save::SaveQueue};

/// Own the single-player worker without moving Bevy's non-Send App across threads.
pub struct ServerHandle {
    // Only bounded window-close waits need a separate acknowledgement.
    stop: Sender<Option<Sender<()>>>,
    worker: JoinHandle<Result<(), ServerError>>,
}

impl ServerHandle {
    /// Wait for startup so invalid saves are reported directly to the client.
    pub fn spawn(
        config: ServerConfig,
        transport: LocalEndpoint,
    ) -> Result<Self, ServerError> {
        let (started, ready) = mpsc::channel();
        let (stop, requests) = mpsc::channel::<Option<Sender<()>>>();
        let worker = thread::Builder::new()
            .name("voxelith-server".into())
            .spawn(move || {
                let mut app = config.build_app(transport)?;
                app.finish();
                app.cleanup();
                tracing::info!("server started");
                let _ = started.send(());
                // Account for update time and wake immediately on shutdown or handle drop.
                let reply = loop {
                    let tick = Instant::now();
                    app.update();
                    match requests.recv_timeout(
                        ServerPlugin::TICK.saturating_sub(tick.elapsed()),
                    ) {
                        Ok(reply) => break reply,
                        Err(RecvTimeoutError::Disconnected) => break None,
                        Err(RecvTimeoutError::Timeout) => {},
                    }
                };
                // Join background writes before committing the final authoritative state.
                let result =
                    app.world_mut().run_system_once(SaveQueue::flush).map_err(
                        |err| ServerError::World(format!("final save: {err}")),
                    )?;
                drop(app);
                tracing::info!("server stopped");
                // Signal only after teardown so join cannot wait on the app.
                if let Some(reply) = reply {
                    let _ = reply.send(());
                }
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
        let _ = self.stop.send(None);
    }

    /// Let the client detect worker exits and panics without blocking the frame.
    pub fn is_finished(&self) -> bool {
        self.worker.is_finished()
    }

    /// Bound window-close waits. A timeout detaches the worker, so reusable sessions
    /// must instead request stop and retain the handle until it can be joined.
    pub fn shutdown(self, timeout: Duration) -> Result<(), ServerError> {
        let (reply, done) = mpsc::channel();
        // recv_timeout also polls an already completed reply with a zero budget.
        if self.stop.send(Some(reply)).is_ok()
            && matches!(
                done.recv_timeout(timeout),
                Err(RecvTimeoutError::Timeout)
            )
        {
            tracing::error!("server shutdown timed out after {timeout:?}");
            return Err(ServerError::World(format!(
                "shutdown timed out after {timeout:?}"
            )));
        }
        self.join()
    }

    /// Forward startup and final save errors, including unexpected worker exits.
    pub fn join(self) -> Result<(), ServerError> {
        self.worker.join().map_err(|_panic| {
            ServerError::World("server thread panicked".into())
        })?
    }
}
