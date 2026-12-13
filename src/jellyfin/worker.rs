//! Jellyfin backend worker. Owns network, protected credentials and disk work.
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{
    Arc, LazyLock, Mutex, Weak,
    atomic::{AtomicU64, Ordering},
    mpsc,
};

use crate::{
    backend::Waker,
    credentials::{NativeStore, PREVIOUS_SERVICE},
    jellyfin::{Account, Challenge, Client, Error, Item, Token, browser::*, remote},
    paths::AppDirs,
};

const LEGACY_SERVICE: &str = "rocks.spotifast.Spotifast.jellyfin";

pub fn spawn(
    dirs: AppDirs,
    waker: Waker,
    events: mpsc::Sender<Event>,
    generation: Arc<AtomicU64>,
    catalog_generation: Arc<AtomicU64>,
) -> mpsc::Sender<Job> {
    let (tx, rx) = mpsc::channel::<Job>();
    std::thread::Builder::new()
        .name("spotifast-jellyfin".into())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build();
            let Ok(runtime) = runtime else {
                return;
            };
            let catalog_runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("spotifast-jellyfin-catalog")
                .enable_all()
                .build();
            let Ok(catalog_runtime) = catalog_runtime else {
                return;
            };
            let mut catalog_tasks: [Option<tokio::task::JoinHandle<()>>; 2] = [None, None];
            let mut combined_search_tasks: Vec<tokio::task::JoinHandle<()>> = Vec::new();
            let mut combined_home_tasks: Vec<tokio::task::JoinHandle<()>> = Vec::new();
            let mut combined_library_tasks: Vec<tokio::task::JoinHandle<()>> = Vec::new();
            let mut remote_task: Option<tokio::task::JoinHandle<()>> = None;
            let mut worker = Worker {
                dirs,
                events,
                generation,
                catalog_generation,
                catalog_request: None,
                waker,
                source: None,
                servers: Vec::new(),
                token: None,
                challenge: None,
                pending_source: None,
                pending_client: None,
                client: None,
            };
            while let Ok(job) = rx.recv() {
                worker.catalog_request = job.catalog_request;
                if let Command::RemotePlayback { source, revision } = job.command {
                    if let Some(previous) = remote_task.take() {
                        previous.abort();
                    }
                    if let Some(source) = source
                        && !matches!(job.proxy, crate::settings::ProxyConfig::Invalid(_))
                        && worker
                            .source
                            .as_ref()
                            .is_some_and(|active| active.same_identity(&source))
                        && let Some(token) = &worker.token
                        && let Ok(client) =
                            remote::client(&source.server_url, &source.device_id, &job.proxy)
                    {
                        let token = Token(token.0.clone());
                        let events = worker.events.clone();
                        let waker = worker.waker.clone();
                        remote_task = Some(catalog_runtime.spawn(remote::run(
                            client,
                            token,
                            move |command| {
                                let _ = events.send(Event {
                                    generation: job.generation,
                                    reply: Reply::RemotePlayback { revision, command },
                                });
                                waker.wake();
                            },
                        )));
                    }
                    continue;
                }
                if !worker.current(job.generation)
                    && !matches!(
                        &job.command,
                        Command::Select(_)
                            | Command::RenameServer(_)
                            | Command::ActivateServer(_)
                            | Command::RemoveServer(_)
                            | Command::Edit { .. }
                            | Command::Playlists(_)
                            | Command::Report(_)
                            | Command::Download { .. }
                    )
                {
                    continue;
                }
                if cancels_catalog(&job.command) {
                    for task in &mut catalog_tasks {
                        if let Some(task) = task.take() {
                            task.abort();
                        }
                    }
                    for task in combined_search_tasks.drain(..) {
                        task.abort();
                    }
                    for task in combined_home_tasks.drain(..) {
                        task.abort();
                    }
                    for task in combined_library_tasks.drain(..) {
                        task.abort();
                    }
                }
                match combined_lane(&job.command) {
                    Some(CombinedLane::Search) => {
                        let Command::SearchAll {
                            request,
                            sources,
                            term,
                            kind,
                        } = &job.command
                        else {
                            unreachable!();
                        };
                        for task in combined_search_tasks.drain(..) {
                            task.abort();
                        }
                        for source in sources.iter().cloned() {
                            let task = CombinedSearchTask {
                                events: worker.events.clone(),
                                waker: worker.waker.clone(),
                                generation: job.generation,
                                request: *request,
                                source,
                                proxy: job.proxy.clone(),
                                term: term.clone(),
                                kind: *kind,
                            };
                            combined_search_tasks
                                .push(catalog_runtime.spawn(run_combined_search(task)));
                        }
                        continue;
                    }
                    Some(CombinedLane::Home) => {
                        let Command::HomeAll { request, sources } = &job.command else {
                            unreachable!();
                        };
                        for task in combined_home_tasks.drain(..) {
                            task.abort();
                        }
                        for source in sources.iter().cloned() {
                            let task = CombinedHomeTask {
                                events: worker.events.clone(),
                                waker: worker.waker.clone(),
                                generation: job.generation,
                                request: *request,
                                source,
                                proxy: job.proxy.clone(),
                            };
                            combined_home_tasks
                                .push(catalog_runtime.spawn(run_combined_home(task)));
                        }
                        continue;
                    }
                    Some(CombinedLane::Library) => {
                        let Command::LibraryAll {
                            request,
                            sources,
                            kind,
                        } = &job.command
                        else {
                            unreachable!();
                        };
                        for task in combined_library_tasks.drain(..) {
                            task.abort();
                        }
                        for source in sources.iter().cloned() {
                            let task = CombinedLibraryTask {
                                events: worker.events.clone(),
                                waker: worker.waker.clone(),
                                generation: job.generation,
                                request: *request,
                                source,
                                proxy: job.proxy.clone(),
                                kind: *kind,
                            };
                            combined_library_tasks
                                .push(catalog_runtime.spawn(run_combined_library(task)));
                        }
                        continue;
                    }
                    None => {}
                }
                if let Some(lane) = catalog_lane(&job.command, job.catalog_request) {
                    let Command::Browse { view, start } = &job.command else {
                        unreachable!("only browse commands use a catalog lane");
                    };
                    if let Some(previous) = catalog_tasks[lane.index()].take() {
                        previous.abort();
                    }
                    match worker.catalog_task(&job, view.clone(), *start) {
                        Ok(task) => {
                            catalog_tasks[lane.index()] = Some(catalog_runtime.spawn(async move {
                                if let Err(error) = run_catalog(&task).await {
                                    task.emit(Reply::Error(error));
                                }
                            }));
                        }
                        Err(error) => worker.emit(job.generation, Reply::Error(error)),
                    }
                    continue;
                }
                if let Command::Download {
                    source,
                    operation,
                    cancel,
                } = job.command
                {
                    use crate::jellyfin::downloads::{self, Operation, Selection};
                    let dirs = worker.dirs.clone();
                    let events = worker.events.clone();
                    let waker = worker.waker.clone();
                    catalog_runtime.spawn(async move {
                        let emit = |reply| {
                            let _ = events.send(Event {
                                generation: job.generation,
                                reply,
                            });
                            waker.wake();
                        };
                        let result = match operation {
                            Operation::List => None,
                            Operation::RemoveAll => Some(
                                downloads::remove_all(&dirs, &source)
                                    .map(|()| "Jellyfin downloads removed."),
                            ),
                            Operation::Remove(item) => Some(
                                downloads::remove(&dirs, &source, &item)
                                    .map(|()| "Jellyfin download removed."),
                            ),
                            Operation::RemoveAlbum { id, visible_tracks } => Some(
                                downloads::remove_album(&dirs, &source, &id, &visible_tracks)
                                    .map(|()| "Jellyfin album download removed."),
                            ),
                            Operation::Save { selection, format } => {
                                let transfer = async {
                                    let (client, token) =
                                        saved_playback_session(&dirs, &source, &job.proxy)?;
                                    client.check_download_permission(&token, format).await?;
                                    let collection = match &selection {
                                        Selection::Track(_) => None,
                                        Selection::Collection(view) => Some(view.clone()),
                                    };
                                    let items = downloads::selection_items(
                                        &source, selection, &client, &token,
                                    )
                                    .await?;
                                    let total = items.len();
                                    emit(Reply::DownloadProgress {
                                        source: source.clone(),
                                        completed: None,
                                        done: 0,
                                        total,
                                    });
                                    for (index, item) in items.iter().enumerate() {
                                        downloads::save(
                                            &dirs, &source, item, format, &client, &token,
                                        )
                                        .await?;
                                        emit(Reply::DownloadProgress {
                                            source: source.clone(),
                                            completed: Some(Box::new(item.clone())),
                                            done: index + 1,
                                            total,
                                        });
                                    }
                                    if let Some(view) = collection {
                                        downloads::save_collection(&dirs, &source, &view, &items)
                                            .await?;
                                    }
                                    Ok("Jellyfin download complete.")
                                };
                                let result = if let Some(cancel) = cancel {
                                    tokio::select! {
                                        result = transfer => result,
                                        _ = cancel.notified() => {
                                            downloads::clear_partial(&dirs, &source).await;
                                            Ok("Jellyfin download canceled.")
                                        },
                                    }
                                } else {
                                    transfer.await
                                };
                                Some(result)
                            }
                        };
                        let items = downloads::list(&dirs, &source);
                        emit(Reply::Downloaded {
                            collections: downloads::collections(&dirs, &source, &items),
                            items,
                            source,
                            result,
                        });
                    });
                    continue;
                }
                if let Err(error) = runtime.block_on(worker.run(&job)) {
                    worker.emit(job.generation, Reply::Error(error));
                }
            }
        })
        .expect("unable to start the Jellyfin backend");
    tx
}

fn catalog_lane(command: &Command, request: Option<u64>) -> Option<CatalogLane> {
    matches!(command, Command::Browse { .. }).then(|| CatalogLane::for_request(request))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CatalogLane {
    View,
    Library,
}

impl CatalogLane {
    fn for_request(request: Option<u64>) -> Self {
        if request.is_some() {
            Self::Library
        } else {
            Self::View
        }
    }

    fn index(self) -> usize {
        match self {
            Self::View => 0,
            Self::Library => 1,
        }
    }
}

fn cancels_catalog(command: &Command) -> bool {
    matches!(
        command,
        Command::Restore
            | Command::Begin(_)
            | Command::Cancel
            | Command::ActivateServer(_)
            | Command::RemoveServer(_)
            | Command::SignOut
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CombinedLane {
    Search,
    Home,
    Library,
}

fn combined_lane(command: &Command) -> Option<CombinedLane> {
    match command {
        Command::SearchAll { .. } => Some(CombinedLane::Search),
        Command::HomeAll { .. } => Some(CombinedLane::Home),
        Command::LibraryAll { .. } => Some(CombinedLane::Library),
        _ => None,
    }
}

struct CatalogTask {
    dirs: AppDirs,
    events: mpsc::Sender<Event>,
    generation_counter: Arc<AtomicU64>,
    catalog_generation: Arc<AtomicU64>,
    generation: u64,
    catalog_request: Option<u64>,
    waker: Waker,
    source: Source,
    token: Token,
    proxy: crate::settings::ProxyConfig,
    view: View,
    start: u32,
}

struct CombinedSearchTask {
    events: mpsc::Sender<Event>,
    waker: Waker,
    generation: u64,
    request: u64,
    source: Source,
    proxy: crate::settings::ProxyConfig,
    term: String,
    kind: Option<crate::jellyfin::catalog::Kind>,
}

struct CombinedHomeTask {
    events: mpsc::Sender<Event>,
    waker: Waker,
    generation: u64,
    request: u64,
    source: Source,
    proxy: crate::settings::ProxyConfig,
}

struct CombinedLibraryTask {
    events: mpsc::Sender<Event>,
    waker: Waker,
    generation: u64,
    request: u64,
    source: Source,
    proxy: crate::settings::ProxyConfig,
    kind: crate::jellyfin::catalog::Kind,
}

impl CombinedSearchTask {
    fn emit(
        self,
        result: Result<Vec<(crate::jellyfin::catalog::Kind, crate::jellyfin::Page<Item>)>, String>,
    ) {
        let _ = self.events.send(Event {
            generation: self.generation,
            reply: Reply::CombinedSearch {
                request: self.request,
                source: self.source,
                result,
            },
        });
        self.waker.wake();
    }
}

impl CombinedHomeTask {
    fn emit(self, result: Result<Rows, String>) {
        let _ = self.events.send(Event {
            generation: self.generation,
            reply: Reply::CombinedHome {
                request: self.request,
                source: self.source,
                result,
            },
        });
        self.waker.wake();
    }
}

impl CombinedLibraryTask {
    fn emit(&self, result: Result<crate::jellyfin::Page<Item>, String>) {
        let _ = self.events.send(Event {
            generation: self.generation,
            reply: Reply::CombinedLibrary {
                request: self.request,
                source: self.source.clone(),
                result,
            },
        });
        self.waker.wake();
    }
}

impl CatalogTask {
    fn current(&self) -> bool {
        self.catalog_request.map_or_else(
            || self.generation_counter.load(Ordering::SeqCst) == self.generation,
            |request| self.catalog_generation.load(Ordering::SeqCst) == request,
        )
    }

    fn emit(&self, reply: Reply) {
        if !self.current() {
            return;
        }
        let reply = match (self.catalog_request, reply) {
            (
                Some(request),
                Reply::Data {
                    rows,
                    context_item,
                    cached,
                },
            ) => Reply::Catalog {
                request,
                source: self.source.clone(),
                rows,
                context_item,
                cached,
            },
            (Some(request), Reply::Error(error)) => Reply::CatalogError { request, error },
            (_, reply) => reply,
        };
        let _ = self.events.send(Event {
            generation: self.generation,
            reply,
        });
        self.waker.wake();
    }
}

struct Worker {
    dirs: AppDirs,
    events: mpsc::Sender<Event>,
    generation: Arc<AtomicU64>,
    catalog_generation: Arc<AtomicU64>,
    catalog_request: Option<u64>,
    waker: Waker,
    source: Option<Source>,
    servers: Vec<Source>,
    token: Option<Token>,
    challenge: Option<Challenge>,
    pending_source: Option<Source>,
    pending_client: Option<Client>,
    client: Option<Client>,
}

#[derive(Serialize, Deserialize)]
struct SavedAccounts {
    servers: Vec<Source>,
    active_id: Option<String>,
}

impl Worker {
    fn current(&self, generation: u64) -> bool {
        self.catalog_request.map_or_else(
            || self.generation.load(Ordering::SeqCst) == generation,
            |request| self.catalog_generation.load(Ordering::SeqCst) == request,
        )
    }
    fn emit(&self, generation: u64, reply: Reply) {
        if self.current(generation) {
            let reply = match (self.catalog_request, reply) {
                (
                    Some(request),
                    Reply::Data {
                        rows,
                        context_item,
                        cached,
                    },
                ) => {
                    let Some(source) = self.source.clone() else {
                        return;
                    };
                    Reply::Catalog {
                        request,
                        source,
                        rows,
                        context_item,
                        cached,
                    }
                }
                (Some(request), Reply::Error(error)) => Reply::CatalogError { request, error },
                (_, reply) => reply,
            };
            let _ = self.events.send(Event { generation, reply });
            self.waker.wake();
        }
    }
    fn catalog_task(&self, job: &Job, view: View, start: u32) -> Result<CatalogTask, String> {
        let source = self.source.clone().ok_or("Connect to a server first.")?;
        let token = self
            .token
            .as_ref()
            .ok_or("Saved sign-in is unavailable. Sign out, then connect again.")?;
        Ok(CatalogTask {
            dirs: self.dirs.clone(),
            events: self.events.clone(),
            generation_counter: self.generation.clone(),
            catalog_generation: self.catalog_generation.clone(),
            generation: job.generation,
            catalog_request: job.catalog_request,
            waker: self.waker.clone(),
            source,
            token: Token(token.0.clone()),
            proxy: job.proxy.clone(),
            view,
            start,
        })
    }
    fn account_file(&self) -> PathBuf {
        self.dirs.state.join("jellyfin-account.json")
    }
    fn revoked_file(&self) -> PathBuf {
        self.dirs.state.join("jellyfin-revoked")
    }
    fn persist_accounts(&self) -> Result<(), String> {
        let accounts = SavedAccounts {
            servers: self.servers.clone(),
            active_id: self.source.as_ref().map(|source| source.id.clone()),
        };
        fastframe_file::write(
            &self.account_file(),
            serde_json::to_vec(&accounts).map_err(|_| "Could not save Jellyfin accounts.")?,
        )
        .map_err(|_| "Could not save Jellyfin accounts.".to_owned())
    }

    async fn load_playlists(
        &self,
        source: &Source,
        proxy: &crate::settings::ProxyConfig,
    ) -> Result<Vec<crate::jellyfin::Item>, String> {
        if !self
            .source
            .as_ref()
            .is_some_and(|current| current.same_identity(source))
        {
            return Err("Jellyfin account changed.".into());
        }
        let token = self.token.as_ref().ok_or("Connect to Jellyfin again.")?;
        let client = Client::new(&source.server_url, &source.device_id, proxy)
            .map_err(|error| error.to_string())?;
        let mut items = Vec::new();
        loop {
            let page = client
                .query(
                    &source.user_id,
                    &crate::jellyfin::catalog::Query::Playlists,
                    items.len() as u32,
                    token,
                )
                .await
                .map_err(|error| error.to_string())?;
            let done = page.items.is_empty()
                || page.start_index.saturating_add(page.items.len() as u32)
                    >= page.total_record_count;
            items.extend(page.items);
            if items.len() > 10000 {
                return Err("The playlist picker exceeds its item limit.".into());
            }
            if done {
                return Ok(items);
            }
        }
    }

    async fn edit_playlist(
        &self,
        source: &Source,
        edit: &PlaylistEdit,
        proxy: &crate::settings::ProxyConfig,
    ) -> Result<Option<(String, String)>, String> {
        if !self
            .source
            .as_ref()
            .is_some_and(|current| current.same_identity(source))
        {
            return Err("Jellyfin account changed. Open the playlist again.".into());
        }
        let token = self
            .token
            .as_ref()
            .ok_or("Connect to Jellyfin again before editing playlists.")?;
        let client = Client::new(&source.server_url, &source.device_id, proxy)
            .map_err(|error| error.to_string())?;
        let result = match edit {
            PlaylistEdit::Create {
                name,
                public,
                items,
            } => {
                let id = client
                    .create_playlist_with_items(&source.user_id, name, *public, items, token)
                    .await
                    .map_err(|error| error.to_string())?;
                return Ok(Some((id, name.clone())));
            }
            PlaylistEdit::Rename { id, name } => client.rename_playlist(id, name, token).await,
            PlaylistEdit::Delete { id } => client.delete_playlist(id, token).await,
            PlaylistEdit::Add { id, items } => {
                client
                    .add_to_playlist(&source.user_id, id, items, token)
                    .await
            }
            PlaylistEdit::Remove { id, entries } => {
                client.remove_playlist_entries(id, entries, token).await
            }
            PlaylistEdit::Move { id, entry, index } => {
                client.move_playlist_entry(id, entry, *index, token).await
            }
        };
        result.map(|()| None).map_err(|error| error.to_string())
    }

    async fn send_report(
        &self,
        source: &Source,
        token: &Token,
        report: &crate::jellyfin::reporting::Report,
        proxy: &crate::settings::ProxyConfig,
    ) -> Result<(), crate::jellyfin::Error> {
        let client = Client::new(&source.server_url, &source.device_id, proxy)?;
        client
            .report_playback(
                &report.playback.item,
                report.playback.position_ms,
                !report.playback.playing,
                report.event,
                token,
            )
            .await
    }

    async fn run(&mut self, job: &Job) -> Result<(), String> {
        let generation = job.generation;
        match &job.command {
            Command::Report(report) => {
                let source = &report.playback.source;
                if !self.servers.iter().any(|saved| saved.id == source.id) {
                    return Ok(());
                }
                let result = if self
                    .source
                    .as_ref()
                    .is_some_and(|current| current.same_identity(source))
                {
                    if let Some(token) = &self.token {
                        self.send_report(source, token, report, &job.proxy).await
                    } else {
                        return Ok(());
                    }
                } else {
                    if let Some(token) = credentials(source.clone(), CredentialOp::Read)? {
                        self.send_report(source, &token, report, &job.proxy).await
                    } else {
                        return Ok(());
                    }
                };
                let error = result.err().map(|error| {
                    format!("Jellyfin listening history could not be updated: {error}")
                });
                let _ = self.events.send(Event {
                    generation,
                    reply: Reply::ReportError {
                        source: source.clone(),
                        error,
                    },
                });
                self.waker.wake();
            }

            Command::Playlists(source) => {
                let result = self.load_playlists(source, &job.proxy).await;
                let _ = self.events.send(Event {
                    generation,
                    reply: Reply::Playlists {
                        source: source.clone(),
                        result,
                    },
                });
                self.waker.wake();
            }

            Command::Edit {
                source,
                request,
                edit,
            } => {
                let result = self.edit_playlist(source, edit, &job.proxy).await;
                if result.is_ok() {
                    // A playlist edit can move rows across page boundaries, so
                    // no cached page for this account remains authoritative.
                    // Finish invalidation before the browser starts its
                    // confirmation refresh.
                    let _ = tokio::fs::remove_dir_all(
                        self.dirs.cache.join("jellyfin").join(&source.id),
                    )
                    .await;
                    self.catalog_generation.fetch_add(1, Ordering::SeqCst);
                }
                let _ = self.events.send(Event {
                    generation,
                    reply: Reply::Edited {
                        source: source.clone(),
                        request: *request,
                        result,
                    },
                });
                self.waker.wake();
            }

            Command::Favorite {
                source,
                request,
                item,
                favorite,
            } => {
                let result = if !self
                    .source
                    .as_ref()
                    .is_some_and(|current| current.same_identity(source))
                {
                    Err("Jellyfin account changed. Open the item again.".into())
                } else {
                    async {
                        let token = self
                            .token
                            .as_ref()
                            .ok_or("Connect to Jellyfin again before changing favorites.")?;
                        let client = Client::new(&source.server_url, &source.device_id, &job.proxy)
                            .map_err(|error| error.to_string())?;
                        client
                            .set_favorite(&source.user_id, item, *favorite, token)
                            .await
                            .map_err(|error| error.to_string())
                    }
                    .await
                };
                if result.is_ok() {
                    let _ = tokio::fs::remove_dir_all(
                        self.dirs.cache.join("jellyfin").join(&source.id),
                    )
                    .await;
                    self.catalog_generation.fetch_add(1, Ordering::SeqCst);
                }
                let _ = self.events.send(Event {
                    generation,
                    reply: Reply::Favorited {
                        source: source.clone(),
                        request: *request,
                        item: item.clone(),
                        favorite: *favorite,
                        result,
                    },
                });
                self.waker.wake();
            }

            Command::Select(provider) => {
                fastframe_file::write(
                    &self.dirs.state.join("browsing-provider.json"),
                    serde_json::to_vec(provider)
                        .map_err(|_| "Could not save provider selection.")?,
                )
                .map_err(|_| "Could not save provider selection.")?;
            }
            Command::RenameServer(source) => {
                if let Some(saved) = self.servers.iter_mut().find(|saved| saved.id == source.id) {
                    *saved = source.clone();
                    if self
                        .source
                        .as_ref()
                        .is_some_and(|active| active.id == source.id)
                    {
                        self.source = Some(source.clone());
                    }
                    self.persist_accounts()?;
                    self.emit(generation, Reply::Renamed(source.clone()));
                }
            }
            Command::Restore => {
                let provider = std::fs::read(self.dirs.state.join("browsing-provider.json"))
                    .ok()
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                    .unwrap_or_default();
                let bytes = std::fs::read(self.account_file()).ok();
                let legacy: Option<Source> = bytes
                    .as_deref()
                    .and_then(|b| serde_json::from_slice(b).ok());
                let registry: Option<SavedAccounts> = bytes
                    .as_deref()
                    .and_then(|b| serde_json::from_slice(b).ok());
                let (mut servers, active_id) = registry
                    .map(|r| (r.servers, r.active_id))
                    .unwrap_or_else(|| (legacy.into_iter().collect(), None));
                servers.retain(valid_source);
                for source in &mut servers {
                    if source.nickname.trim().is_empty() {
                        source.nickname = source
                            .server_url
                            .trim_end_matches('/')
                            .rsplit('/')
                            .next()
                            .unwrap_or("Jellyfin")
                            .to_owned();
                        if source.nickname.is_empty() {
                            source.nickname = "Jellyfin".into();
                        }
                    }
                }
                let legacy_revoked = std::fs::read_to_string(self.revoked_file()).ok();
                servers.retain(|source| legacy_revoked.as_deref() != Some(&source.id));
                self.servers = servers;
                self.source = active_id
                    .and_then(|id| self.servers.iter().find(|source| source.id == id).cloned())
                    .or_else(|| self.servers.first().cloned());
                self.emit(
                    generation,
                    Reply::Restored {
                        source: self.source.clone(),
                        servers: self.servers.clone(),
                        provider,
                    },
                );
                if let Some(source) = &self.source {
                    self.token = credentials(source.clone(), CredentialOp::Read)?;
                    self.client = Some(
                        Client::new(&source.server_url, &source.device_id, &job.proxy)
                            .map_err(|e| e.to_string())?,
                    );
                    if self.token.is_none() {
                        return Err(
                            "Saved sign-in is unavailable. Sign out, then connect again.".into(),
                        );
                    }
                }
            }
            Command::ActivateServer(id) => {
                let source = self
                    .servers
                    .iter()
                    .find(|source| source.id == *id)
                    .cloned()
                    .ok_or("Saved Jellyfin server was not found.")?;
                let token = credentials(source.clone(), CredentialOp::Read)?
                    .ok_or("Saved sign-in is unavailable. Remove this server and connect again.")?;
                let client = Client::new(&source.server_url, &source.device_id, &job.proxy)
                    .map_err(|e| e.to_string())?;
                self.source = Some(source.clone());
                self.token = Some(token);
                self.client = Some(client);
                self.persist_accounts()?;
                self.emit(generation, Reply::Activated(source));
            }
            Command::RemoveServer(id) => {
                if let Some(index) = self.servers.iter().position(|source| source.id == *id) {
                    let source = self.servers.remove(index);
                    if self
                        .source
                        .as_ref()
                        .is_some_and(|active| active.id == source.id)
                    {
                        self.source = None;
                        self.token = None;
                        self.client = None;
                    }
                    self.persist_accounts()?;
                    let _ =
                        std::fs::remove_dir_all(self.dirs.cache.join("jellyfin").join(&source.id));
                    credentials(source, CredentialOp::Delete)?;
                    self.emit(
                        generation,
                        Reply::ServersChanged {
                            servers: self.servers.clone(),
                            active: self.source.clone(),
                        },
                    );
                }
            }
            Command::Begin(server) => {
                let id = format!("{:032x}", rand::random::<u128>());
                let client = Client::new(server, &id, &job.proxy).map_err(|e| e.to_string())?;
                let info = client.server_info().await.map_err(|e| e.to_string())?;
                let challenge = client.initiate().await.map_err(|e| e.to_string())?;
                if !self.current(generation) {
                    return Ok(());
                }
                self.pending_source = Some(Source {
                    id: id.clone(),
                    nickname: String::new(),
                    server_url: client.server_url().into(),
                    server_id: info.id,
                    user_id: String::new(),
                    device_id: id,
                });
                self.emit(generation, Reply::Challenge(challenge.code.clone()));
                self.challenge = Some(challenge);
                self.pending_client = Some(client);
            }
            Command::Poll => {
                let client = self
                    .pending_client
                    .as_ref()
                    .ok_or("Connect to a server first.")?;
                let challenge = self
                    .challenge
                    .as_ref()
                    .ok_or("Quick Connect is no longer active.")?;
                let account = match client.finish(challenge).await {
                    Ok(account) => account,
                    Err(crate::jellyfin::Error::Pending) => {
                        self.emit(generation, Reply::Pending);
                        return Ok(());
                    }
                    Err(error) => return Err(error.to_string()),
                };
                if !self.current(generation) {
                    return Ok(());
                }
                let Account {
                    user_id,
                    server_id,
                    token,
                } = account;
                let mut source = self
                    .pending_source
                    .clone()
                    .ok_or("Connect to a server first.")?;
                if source.server_id != server_id {
                    return Err("Server identity changed during sign-in. Connect again.".into());
                }
                source.user_id = user_id;
                if source.nickname.trim().is_empty() {
                    source.nickname = source
                        .server_url
                        .trim_end_matches('/')
                        .rsplit('/')
                        .next()
                        .unwrap_or("Jellyfin")
                        .to_owned();
                    if source.nickname.is_empty() {
                        source.nickname = "Jellyfin".into();
                    }
                }
                credentials(source.clone(), CredentialOp::Write(token.0.clone()))?;
                if !self.current(generation) {
                    let _ = credentials(source, CredentialOp::Delete);
                    return Ok(());
                }
                self.servers.retain(|saved| saved.id != source.id);
                self.servers.push(source.clone());
                let previous = self.source.clone();
                self.source = Some(source.clone());
                if let Err(error) = self.persist_accounts() {
                    self.source = previous;
                    self.servers.retain(|saved| saved.id != source.id);
                    let _ = credentials(source, CredentialOp::Delete);
                    return Err(error);
                }
                if !self.current(generation) {
                    self.servers.retain(|saved| saved.id != source.id);
                    let _ = self.persist_accounts();
                    let _ = credentials(source, CredentialOp::Delete);
                    return Ok(());
                }
                self.source = Some(source.clone());
                self.token = Some(token);
                self.challenge = None;
                self.pending_source = None;
                self.pending_client = None;
                self.client = Some(
                    Client::new(&source.server_url, &source.device_id, &job.proxy)
                        .map_err(|e| e.to_string())?,
                );
                self.emit(generation, Reply::Connected(source));
            }
            Command::Browse { .. }
            | Command::Download { .. }
            | Command::RemotePlayback { .. }
            | Command::SearchAll { .. }
            | Command::HomeAll { .. }
            | Command::LibraryAll { .. } => {
                unreachable!("catalog reads use the cancellable runtime")
            }
            Command::Recent {
                source,
                request,
                start,
            } => {
                if !self
                    .source
                    .as_ref()
                    .is_some_and(|current| current.same_identity(source))
                {
                    return Ok(());
                }
                let result = async {
                    let token = self
                        .token
                        .as_ref()
                        .ok_or("Saved sign-in is unavailable. Sign out, then connect again.")?;
                    let client = Client::new(&source.server_url, &source.device_id, &job.proxy)
                        .map_err(|error| error.to_string())?;
                    client
                        .query(
                            &source.user_id,
                            &crate::jellyfin::catalog::Query::Recent,
                            *start,
                            token,
                        )
                        .await
                        .map_err(|error| error.to_string())
                }
                .await;
                let reply = match result {
                    Ok(page) => Reply::Recent {
                        request: *request,
                        source: source.clone(),
                        page,
                    },
                    Err(error) => Reply::RecentError {
                        request: *request,
                        source: source.clone(),
                        error,
                    },
                };
                self.emit(generation, reply);
            }
            Command::Cancel => {
                self.challenge = None;
                self.pending_source = None;
                self.pending_client = None;
            }
            Command::SignOut => {
                if let Some(source) = self.source.clone() {
                    self.source = None;
                    self.token = None;
                    self.client = None;
                    self.servers.retain(|saved| saved.id != source.id);
                    self.persist_accounts()?;
                    let _ =
                        std::fs::remove_dir_all(self.dirs.cache.join("jellyfin").join(&source.id));
                    credentials(source, CredentialOp::Delete)?;
                    if let Some(next) = self.servers.first().cloned() {
                        let token = credentials(next.clone(), CredentialOp::Read)?
                            .ok_or("Saved sign-in is unavailable.")?;
                        self.client = Some(
                            Client::new(&next.server_url, &next.device_id, &job.proxy)
                                .map_err(|e| e.to_string())?,
                        );
                        self.token = Some(token);
                        self.source = Some(next);
                        self.persist_accounts()?;
                    }
                }
                self.emit(
                    generation,
                    Reply::Restored {
                        source: self.source.clone(),
                        servers: self.servers.clone(),
                        provider: Provider::Jellyfin,
                    },
                );
            }
        }
        Ok(())
    }
}

async fn run_combined_search(task: CombinedSearchTask) {
    let source = task.source.clone();
    let credential_source = source.clone();
    let result = async {
        let token =
            tokio::task::spawn_blocking(move || credentials(credential_source, CredentialOp::Read))
                .await
                .map_err(|_| "Could not read the saved Jellyfin sign-in.".to_owned())??
                .ok_or("Saved sign-in is unavailable. Sign out, then connect again.")?;
        let client = Client::new(&source.server_url, &source.device_id, &task.proxy)
            .map_err(|error| error.to_string())?;
        let mut sections = Vec::new();
        for category in [
            crate::jellyfin::catalog::Kind::Song,
            crate::jellyfin::catalog::Kind::Artist,
            crate::jellyfin::catalog::Kind::Album,
            crate::jellyfin::catalog::Kind::Playlist,
        ] {
            if task.kind.is_some_and(|kind| kind != category) {
                continue;
            }
            let page = client
                .query(
                    &source.user_id,
                    &crate::jellyfin::catalog::Query::Search {
                        library: None,
                        term: task.term.clone(),
                        kind: category,
                    },
                    0,
                    &token,
                )
                .await
                .map_err(|error| error.to_string())?;
            sections.push((category, page));
        }
        Ok(sections)
    }
    .await;
    task.emit(result);
}

async fn run_combined_home(task: CombinedHomeTask) {
    let source = task.source.clone();
    let credential_source = source.clone();
    let result = async {
        let token =
            tokio::task::spawn_blocking(move || credentials(credential_source, CredentialOp::Read))
                .await
                .map_err(|_| "Could not read the saved Jellyfin sign-in.".to_owned())??
                .ok_or("Saved sign-in is unavailable. Sign out, then connect again.")?;
        let client = Client::new(&source.server_url, &source.device_id, &task.proxy)
            .map_err(|error| error.to_string())?;
        load_home(&client, &source, &token).await
    }
    .await;
    task.emit(result);
}

async fn run_combined_library(task: CombinedLibraryTask) {
    let source = task.source.clone();
    let credential_source = source.clone();
    let result: Result<(Client, Token), String> = async {
        let token =
            tokio::task::spawn_blocking(move || credentials(credential_source, CredentialOp::Read))
                .await
                .map_err(|_| "Could not read the saved Jellyfin sign-in.".to_owned())??
                .ok_or("Saved sign-in is unavailable. Sign out, then connect again.")?;
        let client = Client::new(&source.server_url, &source.device_id, &task.proxy)
            .map_err(|error| error.to_string())?;
        Ok((client, token))
    }
    .await;
    let (client, token) = match result {
        Ok(ready) => ready,
        Err(error) => {
            task.emit(Err(error));
            return;
        }
    };
    // Artist user data does not inherit track plays in Jellyfin. Fetch one
    // bounded recent-audio page alongside the first artist page so deriving
    // the order adds no serial round trip. A history failure must not make the
    // library itself unavailable.
    let (recent, mut first_page) = if task.kind == crate::jellyfin::catalog::Kind::Artist {
        let (recent, page) = tokio::join!(
            client.query(
                &source.user_id,
                &crate::jellyfin::catalog::Query::Recent,
                0,
                &token,
            ),
            client.library_page(&source.user_id, task.kind, 0, &token),
        );
        (recent.ok().map(|page| page.items), Some(page))
    } else {
        (None, None)
    };
    let mut start = 0;
    loop {
        let result = if let Some(page) = first_page.take() {
            page
        } else {
            client
                .library_page(&source.user_id, task.kind, start, &token)
                .await
        };
        let mut page = match result {
            Ok(page) => page,
            Err(error) => {
                task.emit(Err(error.to_string()));
                return;
            }
        };
        if let Some(recent) = &recent {
            crate::jellyfin::catalog::rank_artists_by_recent_tracks(&mut page.items, recent);
        }
        let received = page.items.len() as u32;
        let total = page.total_record_count;
        task.emit(Ok(page));
        start = start.saturating_add(received);
        if received == 0 || start >= total {
            return;
        }
    }
}

async fn load_home(client: &Client, source: &Source, token: &Token) -> Result<Rows, String> {
    let libraries = client
        .music_libraries(&source.user_id, token)
        .await
        .map_err(|error| error.to_string())?;
    let (added, recent, frequent) = tokio::join!(
        client.query(
            &source.user_id,
            &crate::jellyfin::catalog::Query::RecentlyAdded,
            0,
            token,
        ),
        client.query(
            &source.user_id,
            &crate::jellyfin::catalog::Query::Recent,
            0,
            token,
        ),
        client.query(
            &source.user_id,
            &crate::jellyfin::catalog::Query::FrequentlyPlayed,
            0,
            token,
        ),
    );
    let shelf = |result: Result<crate::jellyfin::Page<Item>, Error>| match result {
        Ok(page) => HomeShelf {
            items: page.items,
            error: None,
        },
        Err(error) => HomeShelf {
            items: Vec::new(),
            error: Some(error.to_string()),
        },
    };
    Ok(Rows::Home {
        libraries,
        recently_added: shelf(added),
        recently_played: shelf(recent),
        frequently_played: shelf(frequent),
    })
}

async fn run_catalog(task: &CatalogTask) -> Result<(), String> {
    if !task.current() || matches!(task.view, View::Settings) {
        return Ok(());
    }
    let source = &task.source;
    let path = cache_file(&task.dirs, source, &task.view, task.start);
    let identity = format!("{}:{}:{}", source.id, source.server_id, source.user_id);
    if let Some(rows) = crate::account_cache::read::<Rows>(&path, &identity).await {
        task.emit(Reply::Data {
            rows,
            context_item: None,
            cached: true,
        });
    }
    if !task.current() {
        return Ok(());
    }
    // Every operation uses the proxy policy captured when this read was
    // requested, including a change made while browsing the other provider.
    let client = Client::new(&source.server_url, &source.device_id, &task.proxy)
        .map_err(|error| error.to_string())?;
    let token = &task.token;
    let (rows, context_item) = match &task.view {
        View::Settings => return Ok(()),
        View::Search {
            library,
            term,
            kind,
        } => {
            let mut sections = Vec::new();
            for category in [
                crate::jellyfin::catalog::Kind::Song,
                crate::jellyfin::catalog::Kind::Artist,
                crate::jellyfin::catalog::Kind::Album,
                crate::jellyfin::catalog::Kind::Playlist,
            ] {
                if kind.is_some_and(|kind| kind != category) {
                    continue;
                }
                if !task.current() {
                    return Ok(());
                }
                let page = client
                    .query(
                        &source.user_id,
                        &crate::jellyfin::catalog::Query::Search {
                            library: library.clone(),
                            term: term.clone(),
                            kind: category,
                        },
                        task.start,
                        token,
                    )
                    .await
                    .map_err(|error| error.to_string())?;
                sections.push((category, page));
            }
            (Rows::Search(sections), None)
        }
        View::Catalog { query, .. } => {
            let artist_id = match query {
                crate::jellyfin::catalog::Query::ArtistAlbums { artist, .. }
                | crate::jellyfin::catalog::Query::ArtistSongs { artist, .. } => {
                    Some(artist.as_str())
                }
                _ => None,
            };
            let (page, context_item) = if let Some(artist_id) = artist_id {
                let (page, item) = tokio::join!(
                    client.query(&source.user_id, query, task.start, token),
                    client.item(&source.user_id, artist_id, token),
                );
                (page, item.ok())
            } else {
                (
                    client
                        .query(&source.user_id, query, task.start, token)
                        .await,
                    None,
                )
            };
            let page = page.map_err(|error| error.to_string())?;
            (
                Rows::Items {
                    items: page.items,
                    start: page.start_index,
                    total: page.total_record_count,
                },
                context_item,
            )
        }
        View::Libraries => {
            let rows = load_home(&client, source, token).await?;
            if !task.current() {
                return Ok(());
            }
            (rows, None)
        }
        View::Albums { library_id, .. } => {
            let page = client
                .albums(&source.user_id, library_id, task.start, token)
                .await
                .map_err(|error| error.to_string())?;
            (
                Rows::Items {
                    items: page.items,
                    start: page.start_index,
                    total: page.total_record_count,
                },
                None,
            )
        }
        View::Tracks { album_id, .. } => {
            let (page, item) = tokio::join!(
                client.album_tracks(&source.user_id, album_id, task.start, token),
                client.item(&source.user_id, album_id, token),
            );
            let page = page.map_err(|error| error.to_string())?;
            (
                Rows::Items {
                    items: page.items,
                    start: page.start_index,
                    total: page.total_record_count,
                },
                item.ok(),
            )
        }
    };
    if !task.current() {
        return Ok(());
    }
    // Cache failure must not hide a successful live response.
    let cache_home = match &rows {
        Rows::Home {
            recently_added,
            recently_played,
            frequently_played,
            ..
        } => {
            recently_added.error.is_none()
                && recently_played.error.is_none()
                && frequently_played.error.is_none()
        }
        _ => true,
    };
    if cache_home {
        let _ = crate::account_cache::write(
            &path,
            &crate::account_cache::Cache::new(identity, rows.clone()),
        )
        .await;
    }
    task.emit(Reply::Data {
        rows,
        context_item,
        cached: false,
    });
    Ok(())
}

pub fn cache_file(dirs: &AppDirs, source: &Source, view: &View, start: u32) -> PathBuf {
    use sha2::{Digest, Sha256};
    let key = serde_json::to_vec(&(view, start)).expect("serializable Jellyfin view");
    let name = format!("{:x}.json", Sha256::digest(key));
    dirs.cache.join("jellyfin").join(&source.id).join(name)
}

enum CredentialOp {
    Read,
    Write(String),
    Delete,
}

type AccountLocks = HashMap<String, Weak<Mutex<()>>>;

fn credential_lock(account: &str) -> Arc<Mutex<()>> {
    static LOCKS: LazyLock<Mutex<AccountLocks>> = LazyLock::new(Mutex::default);
    let mut locks = LOCKS.lock().unwrap_or_else(|error| error.into_inner());
    locks.retain(|_, lock| lock.strong_count() != 0);
    if let Some(lock) = locks.get(account).and_then(Weak::upgrade) {
        return lock;
    }
    let lock = Arc::default();
    locks.insert(account.to_owned(), Arc::downgrade(&lock));
    lock
}

fn credentials(source: Source, operation: CredentialOp) -> Result<Option<Token>, String> {
    // OS calls can block on an inaccessible store. Keep them off both the UI
    // and network runtime, with a bounded wait for a useful error.
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let legacy_account = format!("{}:{}", source.id, source.user_id);
        let account = format!("jellyfin:{legacy_account}");
        // Home, Library and sign-in restoration can reach the same account
        // together. Keep its move, saves and deletion ordered.
        let lock = credential_lock(&account);
        let _guard = lock.lock().unwrap_or_else(|error| error.into_inner());
        let result = native_credentials(&account, &legacy_account, operation);
        let _ = tx.send(result);
    });
    rx.recv_timeout(std::time::Duration::from_secs(20))
        .map_err(|_| "The credential store did not respond. Unlock it and try again.".to_owned())?
}

fn native_credentials(
    account: &str,
    legacy_account: &str,
    operation: CredentialOp,
) -> Result<Option<Token>, String> {
    let mut store = NativeStore::default();
    let previous = [
        (PREVIOUS_SERVICE, account),
        (LEGACY_SERVICE, legacy_account),
    ];
    match operation {
        CredentialOp::Read => store
            .read_record(account, &previous)
            .map_err(|_| {
                "Could not read Jellyfin sign-in. Unlock the credential store and retry.".to_owned()
            })?
            .map(|bytes| {
                String::from_utf8(bytes)
                    .ok()
                    .and_then(|value| Token::new(value).ok())
                    .ok_or_else(|| "Saved Jellyfin sign-in is invalid.".to_owned())
            })
            .transpose(),
        CredentialOp::Write(value) => store
            .write_record(account, value.as_bytes())
            .map(|()| None)
            .map_err(|_| "Could not save Jellyfin sign-in in the credential store.".into()),
        CredentialOp::Delete => store
            .delete_record(account, &previous)
            .map(|()| None)
            .map_err(|_| {
                "Sign-in was revoked locally, but the credential store could not delete its token."
                    .into()
            }),
    }
}

fn valid_source(source: &Source) -> bool {
    source.id.len() == 32
        && source.id.bytes().all(|byte| byte.is_ascii_hexdigit())
        && crate::jellyfin::validate_id(&source.user_id).is_ok()
        && crate::jellyfin::validate_id(&source.server_id).is_ok()
}

/// Non-secret saved identity, checked before restoring provider state.
pub(crate) fn saved_playback_source(dirs: &AppDirs) -> Result<Source, String> {
    let bytes = std::fs::read(dirs.state.join("jellyfin-account.json"))
        .map_err(|_| "Sign into Jellyfin in the app first.")?;
    let source: Source = serde_json::from_slice::<SavedAccounts>(&bytes)
        .ok()
        .and_then(|accounts| {
            accounts
                .active_id
                .and_then(|id| {
                    accounts
                        .servers
                        .iter()
                        .find(|source| source.id == id)
                        .cloned()
                })
                .or_else(|| accounts.servers.into_iter().next())
        })
        .or_else(|| serde_json::from_slice(&bytes).ok())
        .filter(valid_source)
        .ok_or("Sign into Jellyfin in the app first.")?;
    if std::fs::read_to_string(dirs.state.join("jellyfin-revoked"))
        .ok()
        .as_deref()
        == Some(&source.id)
    {
        return Err("Saved Jellyfin sign-in was revoked.".into());
    }
    Ok(source)
}

/// Validate a playback source against the local account registry, even offline.
pub(crate) fn validate_saved_source(dirs: &AppDirs, expected: &Source) -> Result<Source, String> {
    let bytes = std::fs::read(dirs.state.join("jellyfin-account.json"))
        .map_err(|_| "Sign into Jellyfin in the app first.")?;
    let saved = serde_json::from_slice::<SavedAccounts>(&bytes)
        .ok()
        .map(|accounts| accounts.servers)
        .unwrap_or_else(|| {
            serde_json::from_slice::<Source>(&bytes)
                .ok()
                .into_iter()
                .collect()
        });
    let source = saved
        .into_iter()
        .find(|source| source.same_identity(expected))
        .filter(valid_source)
        .ok_or("The Jellyfin account changed or was removed. Choose the track again.")?;
    if std::fs::read_to_string(dirs.state.join("jellyfin-revoked"))
        .ok()
        .as_deref()
        == Some(&source.id)
    {
        return Err("Saved Jellyfin sign-in was revoked.".into());
    }
    Ok(source)
}

/// Decoder-worker credential lookup, bound to the account selected at click
/// time. No protected-store call or authenticated request reaches the UI.
pub(crate) fn saved_playback_session(
    dirs: &AppDirs,
    expected: &Source,
    proxy: &crate::settings::ProxyConfig,
) -> Result<(Client, Token), String> {
    let source = validate_saved_source(dirs, expected)?;
    let token = credentials(source.clone(), CredentialOp::Read)?
        .ok_or("Saved Jellyfin sign-in is unavailable.")?;
    let client = Client::new(&source.server_url, &source.device_id, proxy)
        .map_err(|error| error.to_string())?;
    Ok((client, token))
}

/// Explicit development diagnostic, separate from the application transport.
pub fn probe_saved_playback(
    dirs: &AppDirs,
    proxy: &crate::settings::ProxyConfig,
    library_name: Option<&str>,
    audible: bool,
    container: Option<&str>,
) -> Result<crate::jellyfin::spike::Report, String> {
    let source = saved_playback_source(dirs)?;
    if std::fs::read_to_string(dirs.state.join("jellyfin-revoked"))
        .ok()
        .as_deref()
        == Some(&source.id)
    {
        return Err("Saved Jellyfin sign-in was revoked.".into());
    }
    let token = credentials(source.clone(), CredentialOp::Read)?
        .ok_or("Saved Jellyfin sign-in is unavailable.")?;
    let client = Client::new(&source.server_url, &source.device_id, proxy)
        .map_err(|error| error.to_string())?;
    crate::jellyfin::spike::run_for_user(
        client,
        token,
        library_name,
        proxy,
        audible,
        &source.user_id,
        container,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source() -> Source {
        Source {
            id: format!("{:032x}", rand::random::<u128>()),
            nickname: "Test server".into(),
            server_url: "https://music.example/jellyfin/".into(),
            server_id: "server1".into(),
            user_id: "user1".into(),
            device_id: "device1".into(),
        }
    }

    #[test]
    fn catalog_reads_have_independent_cancellation_lanes() {
        let browse = Command::Browse {
            view: View::Libraries,
            start: 0,
        };
        assert_eq!(catalog_lane(&browse, None), Some(CatalogLane::View));
        assert_eq!(catalog_lane(&browse, Some(7)), Some(CatalogLane::Library));
        assert_eq!(catalog_lane(&Command::SignOut, None), None);
        assert_ne!(CatalogLane::View.index(), CatalogLane::Library.index());

        assert!(cancels_catalog(&Command::SignOut));
        assert!(cancels_catalog(&Command::ActivateServer("other".into())));
        assert!(cancels_catalog(&Command::RemoveServer("other".into())));
        assert!(cancels_catalog(&Command::Begin(
            "https://music.example".into()
        )));
        assert!(!cancels_catalog(&Command::RenameServer(source())));
        assert!(!cancels_catalog(&Command::Select(Provider::Spotify)));
    }

    #[test]
    fn combined_catalog_reads_have_independent_cancellation_lanes() {
        let home = Command::HomeAll {
            request: 1,
            sources: vec![source()],
        };
        let search = Command::SearchAll {
            request: 2,
            sources: vec![source()],
            term: "Bonobo".into(),
            kind: None,
        };
        let library = Command::LibraryAll {
            request: 3,
            sources: vec![source()],
            kind: crate::jellyfin::catalog::Kind::Album,
        };

        assert_eq!(combined_lane(&home), Some(CombinedLane::Home));
        assert_eq!(combined_lane(&search), Some(CombinedLane::Search));
        assert_eq!(combined_lane(&library), Some(CombinedLane::Library));
        assert_ne!(combined_lane(&home), combined_lane(&search));
        assert_ne!(combined_lane(&home), combined_lane(&library));
        assert_eq!(combined_lane(&Command::Select(Provider::Spotify)), None);
    }

    #[test]
    fn saved_account_registry_restores_the_selected_account_and_legacy_files() {
        let first = source();
        let mut second = source();
        second.id = "b".repeat(32);
        second.nickname = "Upstairs".into();
        let registry = SavedAccounts {
            servers: vec![first.clone(), second.clone()],
            active_id: Some(second.id.clone()),
        };
        let bytes = serde_json::to_vec(&registry).unwrap();
        let loaded: SavedAccounts = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(loaded.servers.len(), 2);
        assert_eq!(
            loaded
                .active_id
                .and_then(|id| loaded.servers.into_iter().find(|server| server.id == id)),
            Some(second)
        );
        let old_format = serde_json::to_vec(&first).unwrap();
        assert_eq!(
            serde_json::from_slice::<Source>(&old_format).unwrap(),
            first
        );
    }

    #[test]
    fn playback_rejects_replaced_and_revoked_accounts_before_credential_lookup() {
        let source = source();
        let root = std::env::current_dir()
            .unwrap()
            .join("target/jellyfin-account-tests")
            .join(&source.id);
        std::fs::create_dir_all(&root).unwrap();
        let dirs = AppDirs {
            config: root.clone(),
            state: root.clone(),
            cache: root.clone(),
        };
        std::fs::write(
            root.join("jellyfin-account.json"),
            serde_json::to_vec(&source).unwrap(),
        )
        .unwrap();
        let mut other = source.clone();
        other.user_id = "other-user".into();
        let error = saved_playback_session(&dirs, &other, &crate::settings::ProxyConfig::Off)
            .err()
            .unwrap();
        assert!(error.contains("account changed"));
        std::fs::write(root.join("jellyfin-revoked"), &source.id).unwrap();
        let error = saved_playback_session(&dirs, &source, &crate::settings::ProxyConfig::Off)
            .err()
            .unwrap();
        assert!(error.contains("revoked"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn playback_session_lookup_accepts_a_renamed_saved_source() {
        let mut saved = source();
        let mut expected = saved.clone();
        expected.nickname = "Old name".into();
        saved.nickname = "New name".into();
        let root = std::env::current_dir()
            .unwrap()
            .join("target/jellyfin-account-tests")
            .join(&saved.id);
        std::fs::create_dir_all(&root).unwrap();
        let dirs = AppDirs {
            config: root.clone(),
            state: root.clone(),
            cache: root.clone(),
        };
        std::fs::write(
            root.join("jellyfin-account.json"),
            serde_json::to_vec(&saved).unwrap(),
        )
        .unwrap();
        let error = saved_playback_session(&dirs, &expected, &crate::settings::ProxyConfig::Off)
            .err()
            .unwrap();
        assert!(!error.contains("account changed or was removed"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn page_cache_never_crosses_source_account_or_browsing_scope() {
        let root = std::env::current_dir()
            .unwrap()
            .join("target/jellyfin-cache-tests")
            .join(format!("{:032x}", rand::random::<u128>()));
        let dirs = AppDirs {
            config: root.clone(),
            state: root.clone(),
            cache: root.clone(),
        };
        let first = source();
        let second = source();
        let view = View::Albums {
            library_id: "music1".into(),
            name: "Music".into(),
        };
        let path = cache_file(&dirs, &first, &view, 0);
        assert_ne!(path, cache_file(&dirs, &second, &view, 0));
        assert_ne!(path, cache_file(&dirs, &first, &view, 100));
        let rows = Rows::Items {
            items: vec![],
            start: 0,
            total: 0,
        };
        crate::account_cache::write(
            &path,
            &crate::account_cache::Cache::new("source:server:user1".into(), rows),
        )
        .await
        .unwrap();
        assert!(
            crate::account_cache::read::<Rows>(&path, "source:server:user1")
                .await
                .is_some()
        );
        assert!(
            crate::account_cache::read::<Rows>(&path, "source:server:user2")
                .await
                .is_none()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn saved_source_rejects_path_traversal_before_any_cache_or_keychain_access() {
        let mut source = source();
        assert!(valid_source(&source));
        source.id = "../../other".into();
        assert!(!valid_source(&source));
    }

    #[test]
    #[ignore = "manual temporary-token round trip against the unlocked native store"]
    fn native_store_round_trip() {
        let mut source = source();
        source.id = format!("{:032x}", rand::random::<u128>());
        credentials(
            source.clone(),
            CredentialOp::Write("temporary-test-token".into()),
        )
        .unwrap();
        let read = credentials(source.clone(), CredentialOp::Read);
        let removed = credentials(source.clone(), CredentialOp::Delete);
        assert_eq!(read.unwrap().unwrap().0, "temporary-test-token");
        removed.unwrap();
        assert!(credentials(source, CredentialOp::Read).unwrap().is_none());
    }
}
