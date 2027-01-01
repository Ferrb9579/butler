//! The real server in this process, for the tests that talk to it.

use super::common::{AGENT, App, start};
use butler_agent::program::Programs;
use butler_protocol::{Address, ProjectId, Request, ThreadId, TurnId, client::pair};
use butler_server::{Hub, Store, router, store::now};
use std::{fs, os::unix::fs::PermissionsExt, sync::Arc};
use tempfile::TempDir;
use tokio::{net::TcpListener, task::JoinHandle};

/// The real server, with the stand-in agent and one project.
pub struct Server {
    pub folder: TempDir,
    pub hub: Arc<Hub>,
    pub address: Address,
    pub project: ProjectId,
    task: JoinHandle<()>,
}

impl Server {
    pub async fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir_all(folder.path().join("programs")).unwrap();
        fs::create_dir_all(folder.path().join("project")).unwrap();
        let agent = folder.path().join("programs/claude");
        fs::write(&agent, AGENT).unwrap();
        fs::set_permissions(&agent, fs::Permissions::from_mode(0o755)).unwrap();
        Self::open(folder).await
    }

    pub async fn open(folder: TempDir) -> Self {
        let data = folder.path().join("data");
        let store = Store::open(&data).unwrap();
        let project = store
            .add_project(&folder.path().join("project"), None)
            .unwrap()
            .id;
        let programs = Programs::only_in(&folder.path().join("programs"));
        let hub = Hub::start(store, programs, &data).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("127.0.0.1:{}", listener.local_addr().unwrap().port())
            .parse()
            .unwrap();
        let app = router(hub.clone(), "Test server");
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self {
            folder,
            hub,
            address,
            project,
            task,
        }
    }

    pub async fn restart(self) -> Self {
        self.task.abort();
        self.hub.stop().await;
        Self::open(self.folder).await
    }

    pub async fn device(&self, name: &str) -> App {
        let code = self.hub.store().new_code(now()).unwrap();
        let token = pair(&self.address, &code, name)
            .await
            .unwrap()
            .token
            .unwrap();
        App::connect(&self.address, &token)
    }

    pub fn start(&self, thread: ThreadId, turn: TurnId) -> Request {
        start(self.project, thread, turn)
    }
}
