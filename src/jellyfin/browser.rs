//! Main-thread presentation model. Secrets stay in the backend worker.
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

use super::{
    Item, MusicLibrary, Page,
    catalog::{Kind, Query},
};
use crate::{backend::Waker, paths::AppDirs, settings::ProxyConfig};
use serde::{Deserialize, Serialize};

pub use crate::provider::Provider;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Source {
    pub id: String,
    #[serde(default)]
    pub nickname: String,
    pub server_url: String,
    pub server_id: String,
    pub user_id: String,
    pub device_id: String,
}

impl Source {
    /// Whether two saved source records identify the same Jellyfin account.
    /// The nickname is presentation-only and may change while work is in flight.
    pub fn same_identity(&self, other: &Self) -> bool {
        self.id == other.id
            && self.server_url == other.server_url
            && self.server_id == other.server_id
            && self.user_id == other.user_id
            && self.device_id == other.device_id
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum View {
    #[default]
    Libraries,
    Search {
        library: Option<String>,
        term: String,
        kind: Option<Kind>,
    },
    Catalog {
        query: Query,
        name: String,
    },
    Settings,
    Albums {
        library_id: String,
        name: String,
    },
    Tracks {
        library_id: String,
        library_name: String,
        album_id: String,
        name: String,
    },
}

impl View {
    pub fn appends_pages(&self) -> bool {
        self.is_detail() || matches!(self, Self::Albums { .. })
    }

    pub fn is_detail(&self) -> bool {
        matches!(
            self,
            Self::Tracks { .. }
                | Self::Catalog {
                    query: Query::ArtistAlbums { .. } | Query::ArtistSongs { .. },
                    ..
                }
        )
    }
    pub fn context_id(&self) -> Option<&str> {
        match self {
            Self::Tracks { album_id, .. } => Some(album_id),
            Self::Catalog {
                query: Query::PlaylistSongs { playlist },
                ..
            } => Some(playlist),
            Self::Catalog {
                query: Query::ArtistAlbums { artist, .. } | Query::ArtistSongs { artist, .. },
                ..
            } => Some(artist),
            _ => None,
        }
    }
    pub fn track_query(&self) -> Option<&Query> {
        match self {
            Self::Catalog {
                query:
                    query @ (Query::PlaylistSongs { .. }
                    | Query::ArtistSongs { .. }
                    | Query::History { .. }
                    | Query::Search {
                        kind: Kind::Song, ..
                    }),
                ..
            } => Some(query),
            _ => None,
        }
    }
    pub fn is_tracks(&self) -> bool {
        matches!(self, Self::Tracks { .. }) || self.track_query().is_some()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Rows {
    Libraries(Vec<MusicLibrary>),
    Home {
        libraries: Vec<MusicLibrary>,
        recently_added: HomeShelf,
        recently_played: HomeShelf,
        frequently_played: HomeShelf,
    },
    Search(Vec<(Kind, super::Page<Item>)>),
    Items {
        items: Vec<Item>,
        start: u32,
        total: u32,
    },
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HomeShelf {
    pub items: Vec<Item>,
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub enum PlaylistEdit {
    Create {
        name: String,
        public: bool,
        items: Vec<String>,
    },
    Rename {
        id: String,
        name: String,
    },
    Delete {
        id: String,
    },
    Add {
        id: String,
        items: Vec<String>,
    },
    Remove {
        id: String,
        entries: Vec<String>,
    },
    Move {
        id: String,
        entry: String,
        index: u32,
    },
}

pub enum Command {
    Download {
        source: Source,
        operation: super::downloads::Operation,
        cancel: Option<Arc<tokio::sync::Notify>>,
    },
    Report(super::reporting::Report),
    RemotePlayback {
        source: Option<Source>,
        revision: u64,
    },
    Playlists(Source),
    Edit {
        source: Source,
        request: u64,
        edit: PlaylistEdit,
    },
    Favorite {
        source: Source,
        request: u64,
        item: String,
        favorite: bool,
    },
    Restore,
    Begin(String),
    Poll,
    Browse {
        view: View,
        start: u32,
    },
    Recent {
        source: Source,
        request: u64,
        start: u32,
    },
    Cancel,
    RenameServer(Source),
    ActivateServer(String),
    RemoveServer(String),
    SignOut,
    Select(Provider),
    SearchAll {
        request: u64,
        sources: Vec<Source>,
        term: String,
        kind: Option<Kind>,
    },
    HomeAll {
        request: u64,
        sources: Vec<Source>,
    },
    LibraryAll {
        request: u64,
        sources: Vec<Source>,
        kind: Kind,
    },
}

pub struct Job {
    pub catalog_request: Option<u64>,
    pub generation: u64,
    pub proxy: ProxyConfig,
    pub command: Command,
}

pub enum Reply {
    Downloaded {
        source: Source,
        items: Vec<Item>,
        collections: Vec<super::downloads::Collection>,
        result: Option<Result<&'static str, String>>,
    },
    DownloadProgress {
        source: Source,
        completed: Option<Box<Item>>,
        done: usize,
        total: usize,
    },
    ReportError {
        source: Source,
        error: Option<String>,
    },
    RemotePlayback {
        revision: u64,
        command: super::remote::Command,
    },
    Playlists {
        source: Source,
        result: Result<Vec<Item>, String>,
    },
    Edited {
        source: Source,
        request: u64,
        result: Result<Option<(String, String)>, String>,
    },
    Favorited {
        source: Source,
        request: u64,
        item: String,
        favorite: bool,
        result: Result<(), String>,
    },
    Catalog {
        request: u64,
        source: Source,
        rows: Rows,
        context_item: Option<Item>,
        cached: bool,
    },
    CatalogError {
        request: u64,
        error: String,
    },
    CombinedSearch {
        request: u64,
        source: Source,
        result: Result<Vec<(Kind, Page<Item>)>, String>,
    },
    CombinedHome {
        request: u64,
        source: Source,
        result: Result<Rows, String>,
    },
    CombinedLibrary {
        request: u64,
        source: Source,
        result: Result<Page<Item>, String>,
    },
    Recent {
        request: u64,
        source: Source,
        page: Page<Item>,
    },
    RecentError {
        request: u64,
        source: Source,
        error: String,
    },
    Restored {
        source: Option<Source>,
        servers: Vec<Source>,
        provider: Provider,
    },
    Challenge(String),
    Pending,
    Connected(Source),
    Data {
        rows: Rows,
        context_item: Option<Item>,
        cached: bool,
    },
    SignedOut,
    Renamed(Source),
    ServersChanged {
        servers: Vec<Source>,
        active: Option<Source>,
    },
    Activated(Source),
    Error(String),
}

pub struct Event {
    pub generation: u64,
    pub reply: Reply,
}

#[derive(Default)]
pub struct Catalog {
    pub kind: Kind,
    pub library: Option<MusicLibrary>,
    pub items: Vec<Item>,
    pub busy: bool,
    pub error: Option<String>,
    pub filter: String,
    pub sort: Option<crate::settings::LibrarySort>,
}

#[derive(Clone, Debug)]
pub struct CombinedSearchSource {
    pub source: Source,
    pub sections: Option<Vec<(Kind, Page<Item>)>>,
    pub error: Option<String>,
    pub loading: bool,
}

#[derive(Clone, Debug, Default)]
pub struct CombinedSearch {
    pub request: u64,
    pub term: String,
    pub kind: Option<Kind>,
    pub sources: Vec<CombinedSearchSource>,
    waiting_for_accounts: bool,
}

#[derive(Clone, Debug)]
pub struct CombinedHomeSource {
    pub source: Source,
    pub rows: Option<Rows>,
    pub error: Option<String>,
    pub loading: bool,
}

#[derive(Clone, Debug, Default)]
pub struct CombinedHome {
    pub request: u64,
    pub sources: Vec<CombinedHomeSource>,
}

#[derive(Clone, Debug)]
pub struct CombinedLibrarySource {
    pub source: Source,
    pub items: Option<Vec<Item>>,
    pub error: Option<String>,
    pub loading: bool,
}

#[derive(Clone, Debug, Default)]
pub struct CombinedLibrary {
    pub request: u64,
    pub kind: Kind,
    pub sources: Vec<CombinedLibrarySource>,
}

struct AlbumGrid {
    source: Source,
    view: View,
    rows: Rows,
    filter: String,
    cached: bool,
}

pub struct Browser {
    pub enabled: bool,
    pub provider: Provider,
    pub combined_search: CombinedSearch,
    pub combined_home: CombinedHome,
    pub combined_library: CombinedLibrary,
    pub server_input: String,
    pub source: Option<Source>,
    pub servers: Vec<Source>,
    pub code: Option<String>,
    pub view: View,
    pub rows: Option<Rows>,
    pub libraries: Vec<MusicLibrary>,
    pub album: Option<Item>,
    pub play_album: Option<String>,
    pub catalog: Catalog,
    pub catalog_generation: Arc<AtomicU64>,
    pub data_revision: u64,
    pub busy: bool,
    pub cached: bool,
    cache_bypass_generation: Option<u64>,
    pub error: Option<String>,
    pub start: u32,
    pending_page_start: Option<u32>,
    album_grid: Option<AlbumGrid>,
    pub filter: String,
    pub reporter: super::reporting::Reporter,
    pub report_error: Option<String>,
    remote_target: Option<(Source, ProxyConfig)>,
    remote_revision: u64,
    pub(crate) remote_commands: Vec<super::remote::Command>,
    pub(crate) offline_catalog: bool,
    download_index_loading: bool,
    pub download_pending: bool,
    pub download_cancel: Option<Arc<tokio::sync::Notify>>,
    pub download_result: Option<Result<&'static str, String>>,
    pub download_progress: Option<(usize, usize)>,
    pub(crate) download_origin: Option<(Source, View)>,
    pub downloaded_items: Vec<Item>,
    pub downloaded_collections: Vec<super::downloads::Collection>,
    download_source: Option<Source>,
    pub playlists: Vec<Item>,
    pub playlists_loading: bool,
    pub playlists_error: Option<String>,
    pub recent_items: Vec<Item>,
    pub recent_total: u32,
    pub recent_loading: bool,
    pub recent_loaded_once: bool,
    pub recent_error: Option<String>,
    pub recent_request: u64,
    pub edit_request: u64,
    pub edit_busy: bool,
    pub edit_error: Option<String>,
    pub edit_completed: bool,
    pub favorite_request: u64,
    pub favorite_busy: bool,
    edit_previous: Option<View>,
    edit_rows: Option<Rows>,
    edit_generation: u64,
    edit_deleted: Option<String>,
    pub dialog_source: Option<Source>,
    pub search_input: String,
    pub search_kind: Option<Kind>,
    pub search_typed_at: Option<Instant>,
    activation_view: Option<View>,
    pub history: Vec<(View, u32)>,
    pub history_index: usize,
    generation: Arc<AtomicU64>,
    tx: Option<mpsc::Sender<Job>>,
    rx: mpsc::Receiver<Event>,
    initialized: bool,
    selection_changed: bool,
    poll_at: Option<Instant>,
    expires: Option<Instant>,
}

impl Browser {
    pub fn new(dirs: AppDirs, waker: Waker, enabled: bool) -> Self {
        let (events, rx) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let catalog_generation = Arc::new(AtomicU64::new(0));
        let tx = enabled.then(|| {
            crate::backend::jellyfin::spawn(
                dirs,
                waker,
                events,
                generation.clone(),
                catalog_generation.clone(),
            )
        });
        Self {
            enabled,
            provider: if enabled {
                Provider::Jellyfin
            } else {
                Provider::Spotify
            },
            combined_search: CombinedSearch::default(),
            combined_home: CombinedHome::default(),
            combined_library: CombinedLibrary::default(),
            server_input: String::new(),
            source: None,
            servers: Vec::new(),
            code: None,
            view: View::Libraries,
            rows: None,
            libraries: Vec::new(),
            album: None,
            play_album: None,
            catalog: Catalog::default(),
            catalog_generation,
            data_revision: 0,
            busy: false,
            cached: false,
            cache_bypass_generation: None,
            error: None,
            start: 0,
            pending_page_start: None,
            album_grid: None,
            filter: String::new(),
            reporter: super::reporting::Reporter::default(),
            remote_target: None,
            remote_revision: 0,
            remote_commands: Vec::new(),
            report_error: None,
            offline_catalog: false,
            download_index_loading: false,
            download_pending: false,
            download_cancel: None,
            download_result: None,
            download_progress: None,
            download_origin: None,
            downloaded_items: Vec::new(),
            downloaded_collections: Vec::new(),
            download_source: None,
            playlists: Vec::new(),
            playlists_loading: false,
            playlists_error: None,
            recent_items: Vec::new(),
            recent_total: 0,
            recent_loading: false,
            recent_loaded_once: false,
            recent_error: None,
            recent_request: 0,
            edit_request: 0,
            edit_busy: false,
            edit_error: None,
            edit_completed: false,
            favorite_request: 0,
            favorite_busy: false,
            edit_previous: None,
            edit_rows: None,
            edit_generation: 0,
            edit_deleted: None,
            dialog_source: None,
            search_input: String::new(),
            search_kind: None,
            search_typed_at: None,
            activation_view: None,
            history: vec![(View::Libraries, 0)],
            history_index: 0,
            generation,
            tx,
            rx,
            initialized: false,
            selection_changed: false,
            poll_at: None,
            expires: None,
        }
    }

    pub fn poll(&mut self, proxy: &ProxyConfig) {
        if !self.enabled {
            return;
        }
        // Spotify restores protected proxy credentials first; never bypass a
        // temporarily invalid configuration with a direct connection.
        if !self.initialized && (self.offline_catalog || !matches!(proxy, ProxyConfig::Invalid(_)))
        {
            self.initialized = true;
            self.busy = true;
            self.send(proxy, Command::Restore);
        }
        while let Ok(event) = self.rx.try_recv() {
            if !matches!(
                &event.reply,
                Reply::Catalog { .. }
                    | Reply::CatalogError { .. }
                    | Reply::CombinedSearch { .. }
                    | Reply::CombinedHome { .. }
                    | Reply::CombinedLibrary { .. }
                    | Reply::Edited { .. }
                    | Reply::Favorited { .. }
                    | Reply::Playlists { .. }
                    | Reply::ReportError { .. }
                    | Reply::RemotePlayback { .. }
                    | Reply::Downloaded { .. }
                    | Reply::DownloadProgress { .. }
                    | Reply::Recent { .. }
                    | Reply::RecentError { .. }
            ) && event.generation != self.generation.load(Ordering::SeqCst)
            {
                continue;
            }
            self.apply(event.reply, proxy);
        }
        if self.download_source != self.source {
            self.download_source = self.source.clone();
            self.downloaded_items.clear();
            self.downloaded_collections.clear();
            self.refresh_download_index(proxy);
        }
        if self
            .expires
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            self.cancel(proxy);
            self.error = Some("Quick Connect expired. Connect again for a new code.".into());
        } else if self
            .poll_at
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            self.poll_at = None;
            self.send(proxy, Command::Poll);
        }
    }

    pub(crate) fn download_index_loading(&self) -> bool {
        self.download_index_loading || (self.offline_catalog && self.busy && self.source.is_none())
    }

    pub(crate) fn refresh_download_index(&mut self, proxy: &ProxyConfig) {
        if let Some(source) = self.source.clone() {
            self.download_index_loading = true;
            self.send(
                proxy,
                Command::Download {
                    source,
                    operation: super::downloads::Operation::List,
                    cancel: None,
                },
            );
        } else {
            self.download_index_loading = false;
        }
    }

    pub(crate) fn shows_download_progress(&self) -> bool {
        (self.download_cancel.is_some() || self.download_progress.is_some())
            && self.download_origin.as_ref().is_some_and(|(source, view)| {
                *view == self.view
                    && self
                        .source
                        .as_ref()
                        .is_some_and(|current| current.same_identity(source))
            })
    }

    fn apply(&mut self, reply: Reply, proxy: &ProxyConfig) {
        match reply {
            Reply::Downloaded {
                source,
                items,
                collections,
                result,
            } => {
                if let Some(result) = result {
                    self.download_pending = false;
                    self.download_cancel = None;
                    self.download_progress = None;
                    self.download_origin = None;
                    self.download_result = Some(result);
                }
                if self
                    .source
                    .as_ref()
                    .is_some_and(|current| current.same_identity(&source))
                {
                    self.download_index_loading = false;
                    self.downloaded_items = items;
                    self.downloaded_collections = collections;
                }
            }
            Reply::DownloadProgress {
                source,
                completed,
                done,
                total,
            } => {
                self.download_progress = Some((done, total));
                if let Some(item) = completed
                    && self
                        .source
                        .as_ref()
                        .is_some_and(|current| current.same_identity(&source))
                    && !self
                        .downloaded_items
                        .iter()
                        .any(|saved| saved.id == item.id)
                {
                    self.downloaded_items.push(*item);
                }
            }
            Reply::ReportError { source, error } => {
                if self
                    .source
                    .as_ref()
                    .is_some_and(|current| current.same_identity(&source))
                {
                    self.report_error = error;
                }
            }
            Reply::RemotePlayback { revision, command } => {
                if revision == self.remote_revision && self.remote_target.is_some() {
                    self.remote_commands.push(command);
                }
            }
            Reply::Playlists { source, result } => {
                if !self
                    .source
                    .as_ref()
                    .is_some_and(|current| current.same_identity(&source))
                {
                    return;
                }
                self.playlists_loading = false;
                match result {
                    Ok(items) => {
                        self.playlists = items;
                        self.playlists_error = None;
                    }
                    Err(error) => self.playlists_error = Some(error),
                }
            }

            Reply::Edited {
                source,
                request,
                result,
            } => {
                if !self
                    .source
                    .as_ref()
                    .is_some_and(|current| current.same_identity(&source))
                    || self.edit_request != request
                {
                    return;
                }
                self.edit_busy = false;
                let unchanged = self.generation.load(Ordering::SeqCst) == self.edit_generation;
                match result {
                    Ok(created) => {
                        self.edit_error = None;
                        self.edit_completed = true;
                        self.load_playlists(proxy);
                        if let Some((id, name)) = created.filter(|_| unchanged) {
                            self.browse(
                                View::Catalog {
                                    query: Query::PlaylistSongs { playlist: id },
                                    name,
                                },
                                0,
                                proxy,
                            );
                        } else if self
                            .edit_deleted
                            .as_deref()
                            .is_some_and(|id| self.view.context_id() == Some(id))
                        {
                            self.browse(View::Libraries, 0, proxy);
                        } else if unchanged {
                            self.load_view(self.view.clone(), self.start, proxy);
                            self.cache_bypass_generation =
                                Some(self.generation.load(Ordering::SeqCst));
                        }
                        self.edit_previous = None;
                        self.edit_rows = None;
                        self.edit_deleted = None;
                    }
                    Err(error) => {
                        self.edit_error = Some(error);
                        let view = self
                            .edit_previous
                            .take()
                            .unwrap_or_else(|| self.view.clone());
                        if unchanged {
                            self.rows = self.edit_rows.take();
                            self.load_view(view, self.start, proxy);
                        } else {
                            self.edit_rows = None;
                        }
                        self.edit_deleted = None;
                    }
                }
                if let Some(library) = self.catalog.library.clone() {
                    self.select_catalog(library, proxy);
                }
            }

            Reply::Favorited {
                source,
                request,
                item,
                favorite,
                result,
            } => {
                if !self
                    .source
                    .as_ref()
                    .is_some_and(|current| current.same_identity(&source))
                    || self.favorite_request != request
                {
                    return;
                }
                self.favorite_busy = false;
                match result {
                    Ok(()) => {
                        self.edit_error = None;
                        self.data_revision = self.data_revision.wrapping_add(1);
                    }
                    Err(error) => {
                        self.set_item_favorite(&item, !favorite);
                        self.edit_error = Some(error);
                    }
                }
            }

            Reply::Catalog {
                request,
                source,
                rows:
                    Rows::Items {
                        items,
                        start,
                        total,
                    },
                cached,
                context_item,
            } if request == self.catalog_generation.load(Ordering::SeqCst)
                && self
                    .source
                    .as_ref()
                    .is_some_and(|current| current.same_identity(&source)) =>
            {
                if let Some(item) = context_item {
                    self.album = Some(item);
                }
                if start == 0 {
                    self.catalog.items.clear();
                }
                if start as usize > self.catalog.items.len() || (items.is_empty() && start < total)
                {
                    self.catalog.error = Some(
                        "Jellyfin returned an incomplete library page. Retry the library refresh."
                            .into(),
                    );
                    self.catalog.busy = false;
                    return;
                }
                self.catalog.items.truncate(start as usize);
                let next = start + items.len() as u32;
                self.catalog.items.extend(items);
                if !cached {
                    if next < total && next > start {
                        self.request_catalog_page(next, proxy);
                    } else {
                        self.catalog.busy = false;
                    }
                }
            }
            Reply::CatalogError { request, error }
                if request == self.catalog_generation.load(Ordering::SeqCst) =>
            {
                self.catalog.error = Some(error);
                self.catalog.busy = false;
            }
            Reply::Catalog { .. } | Reply::CatalogError { .. } => {}
            Reply::CombinedSearch {
                request,
                source,
                result,
            } => {
                if request != self.combined_search.request {
                    return;
                }
                let Some(entry) = self
                    .combined_search
                    .sources
                    .iter_mut()
                    .find(|entry| entry.source.same_identity(&source))
                else {
                    return;
                };
                entry.loading = false;
                match result {
                    Ok(sections) => {
                        entry.sections = Some(sections);
                        entry.error = None;
                    }
                    Err(error) => entry.error = Some(error),
                }
            }
            Reply::CombinedHome {
                request,
                source,
                result,
            } => {
                if request != self.combined_home.request {
                    return;
                }
                let Some(entry) = self
                    .combined_home
                    .sources
                    .iter_mut()
                    .find(|entry| entry.source.same_identity(&source))
                else {
                    return;
                };
                entry.loading = false;
                match result {
                    Ok(rows @ Rows::Home { .. }) => {
                        entry.rows = Some(rows);
                        entry.error = None;
                    }
                    Ok(_) => {
                        entry.error = Some("Jellyfin returned an unexpected Home page.".into())
                    }
                    Err(error) => entry.error = Some(error),
                }
            }
            Reply::CombinedLibrary {
                request,
                source,
                result,
            } => {
                if request != self.combined_library.request {
                    return;
                }
                let Some(entry) = self
                    .combined_library
                    .sources
                    .iter_mut()
                    .find(|entry| entry.source.same_identity(&source))
                else {
                    return;
                };
                match result {
                    Ok(page) => {
                        if page.start_index == 0 {
                            entry.items = Some(page.items);
                        } else if entry.items.as_ref().map(Vec::len)
                            == Some(page.start_index as usize)
                        {
                            entry.items.get_or_insert_default().extend(page.items);
                        } else {
                            entry.loading = false;
                            entry.error = Some(
                                "Jellyfin returned an incomplete Library page. Refresh the Library."
                                    .into(),
                            );
                            return;
                        }
                        entry.loading = entry.items.as_ref().map(Vec::len).unwrap_or_default()
                            < page.total_record_count as usize;
                        entry.error = None;
                    }
                    Err(error) => {
                        entry.loading = false;
                        entry.error = Some(error);
                    }
                }
            }
            Reply::Recent {
                request,
                source,
                page,
            } if request == self.recent_request
                && self
                    .source
                    .as_ref()
                    .is_some_and(|current| current.same_identity(&source)) =>
            {
                if page.start_index as usize > self.recent_items.len() {
                    self.recent_error = Some(
                        "Jellyfin returned an incomplete recent-history page. Retry loading Recent."
                            .into(),
                    );
                } else {
                    self.recent_items.truncate(page.start_index as usize);
                    self.recent_items.extend(page.items);
                    self.recent_total = page.total_record_count;
                    self.recent_error = None;
                }
                self.recent_loading = false;
                self.recent_loaded_once = true;
            }
            Reply::RecentError {
                request,
                source,
                error,
            } if request == self.recent_request
                && self
                    .source
                    .as_ref()
                    .is_some_and(|current| current.same_identity(&source)) =>
            {
                self.recent_loading = false;
                self.recent_loaded_once = true;
                self.recent_error = Some(error);
            }
            Reply::Recent { .. } | Reply::RecentError { .. } => {}
            Reply::Restored {
                source,
                servers,
                provider,
            } => {
                self.servers = servers;
                if std::mem::take(&mut self.combined_search.waiting_for_accounts)
                    && !self.servers.is_empty()
                {
                    self.search_all(
                        self.combined_search.term.clone(),
                        self.combined_search.kind,
                        proxy,
                    );
                }
                self.error = None;
                if !self.selection_changed {
                    self.provider = provider;
                }
                self.busy = false;
                let changed = self.source.as_ref().map(|source| &source.id)
                    != source.as_ref().map(|source| &source.id);
                if changed {
                    self.clear_recent();
                    self.rows = None;
                    self.catalog = Catalog::default();
                    self.libraries.clear();
                    self.playlists.clear();
                }
                self.source = source.clone();
                if let Some(source) = source {
                    self.server_input = source.server_url.clone();
                    if !self.offline_catalog {
                        self.browse(View::Libraries, 0, proxy);
                        self.load_playlists(proxy);
                    }
                }
            }
            Reply::Renamed(source) => {
                if self
                    .source
                    .as_ref()
                    .is_some_and(|active| active.id == source.id)
                {
                    self.source = Some(source.clone());
                }
                if let Some(saved) = self.servers.iter_mut().find(|saved| saved.id == source.id) {
                    *saved = source;
                }
            }
            Reply::ServersChanged { servers, active } => {
                self.servers = servers;
                if self.combined_home.request != 0 {
                    self.load_all_home(true, proxy);
                }
                if self.combined_library.request != 0 {
                    self.load_all_library(self.combined_library.kind, true, proxy);
                }
                let changed = self.source.as_ref().map(|source| &source.id)
                    != active.as_ref().map(|source| &source.id);
                if changed {
                    self.source = active.clone();
                    if let Some(source) = active {
                        self.server_input = source.server_url;
                        self.reset_for_server_switch();
                        self.browse(View::Libraries, 0, proxy);
                        self.load_playlists(proxy);
                    } else {
                        self.reset_for_server_switch();
                        self.busy = false;
                    }
                }
            }
            Reply::Activated(source) => {
                self.source = Some(source.clone());
                self.server_input = source.server_url.clone();
                self.reset_for_server_switch();
                let view = self.activation_view.take().unwrap_or(View::Libraries);
                self.browse(view, 0, proxy);
                self.load_playlists(proxy);
            }
            Reply::Challenge(code) => {
                self.code = Some(code);
                self.poll_at = Some(Instant::now() + Duration::from_secs(5));
                self.expires = Some(Instant::now() + Duration::from_secs(300));
            }
            Reply::Pending => self.poll_at = Some(Instant::now() + Duration::from_secs(5)),
            Reply::Connected(source) => {
                if self
                    .source
                    .as_ref()
                    .is_some_and(|saved| !saved.same_identity(&source))
                {
                    self.reset_for_server_switch();
                }
                self.source = Some(source);
                if let Some(source) = self.source.clone() {
                    self.servers.retain(|saved| saved.id != source.id);
                    self.servers.push(source);
                }
                self.clear_challenge();
                self.browse(View::Libraries, 0, proxy);
                self.load_playlists(proxy);
            }
            Reply::Data {
                mut rows,
                context_item,
                cached,
            } => {
                if cached
                    && self.cache_bypass_generation == Some(self.generation.load(Ordering::SeqCst))
                {
                    return;
                }
                if !cached {
                    self.cache_bypass_generation = None;
                }
                if let Some(expected) = self.pending_page_start {
                    if let (
                        Some(Rows::Items {
                            items: current,
                            start: 0,
                            ..
                        }),
                        Rows::Items {
                            items,
                            start,
                            total,
                        },
                    ) = (&mut self.rows, &mut rows)
                        && *start == expected
                        && current.len() >= expected as usize
                        && (!items.is_empty() || expected >= *total)
                    {
                        current.truncate(expected as usize);
                        current.append(items);
                        rows = Rows::Items {
                            items: std::mem::take(current),
                            start: 0,
                            total: *total,
                        };
                    } else {
                        if cached {
                            return;
                        }
                        self.pending_page_start = None;
                        self.busy = false;
                        self.error = Some("Jellyfin returned an unexpected page.".into());
                        return;
                    }
                    if !cached {
                        self.pending_page_start = None;
                    }
                }
                if let Some(item) = context_item {
                    self.album = Some(item);
                }
                if !cached {
                    self.data_revision = self.data_revision.wrapping_add(1);
                }
                if let Rows::Libraries(libraries) = &rows {
                    self.libraries = libraries.clone();
                    if self.catalog.library.is_none()
                        && let Some(library) = libraries.first()
                    {
                        self.select_catalog(library.clone(), proxy);
                    }
                }
                if let Rows::Home { libraries, .. } = &rows {
                    self.libraries = libraries.clone();
                    if self.catalog.library.is_none()
                        && let Some(library) = libraries.first()
                    {
                        self.select_catalog(library.clone(), proxy);
                    }
                }
                self.rows = Some(rows);
                self.cached = cached;
                self.busy = cached;
            }
            Reply::SignedOut => {
                self.clear_recent();
                self.source = None;
                self.busy = false;
            }
            Reply::Error(error) => {
                self.cache_bypass_generation = None;
                self.pending_page_start = None;
                self.play_album = None;
                self.error = Some(error);
                self.busy = false;
                self.clear_challenge();
            }
        }
    }

    pub fn report_playback(
        &mut self,
        snapshot: &super::transport::Snapshot,
        controls_output: bool,
        proxy: &ProxyConfig,
    ) {
        let current = self
            .source
            .as_ref()
            .filter(|source| {
                controls_output
                    && !snapshot.finished
                    && snapshot.source_id.as_deref() == Some(&source.id)
            })
            .and_then(|source| {
                snapshot
                    .item
                    .as_ref()
                    .map(|item| super::reporting::Playback {
                        source: source.clone(),
                        item: item.id.clone(),
                        position_ms: snapshot.position_ms,
                        playing: snapshot.playing,
                        loading: snapshot.loading,
                    })
            });
        let remote_source = current
            .as_ref()
            .filter(|playback| {
                (playback.playing && !playback.loading)
                    || self
                        .remote_target
                        .as_ref()
                        .is_some_and(|(source, _)| source.same_identity(&playback.source))
            })
            .map(|playback| &playback.source);
        let changed = match (&self.remote_target, remote_source) {
            (Some((old_source, old_proxy)), Some(source)) => {
                !old_source.same_identity(source) || old_proxy != proxy
            }
            (None, None) => false,
            _ => true,
        };
        let change = changed.then(|| remote_source.cloned());
        for report in self.reporter.update(current, Instant::now()) {
            self.send(proxy, Command::Report(report));
        }
        if let Some(remote_source) = change {
            self.remote_revision = self.remote_revision.wrapping_add(1);
            self.remote_commands.clear();
            self.remote_target = remote_source.clone().map(|source| (source, proxy.clone()));
            self.send(
                proxy,
                Command::RemotePlayback {
                    source: remote_source,
                    revision: self.remote_revision,
                },
            );
        }
    }

    pub(crate) fn owns_remote_playback(&self, source_id: Option<&str>) -> bool {
        self.remote_target.as_ref().is_some_and(|(source, _)| {
            source_id == Some(source.id.as_str())
                && self
                    .source
                    .as_ref()
                    .is_some_and(|current| current.same_identity(source))
        })
    }

    pub fn load_playlists(&mut self, proxy: &ProxyConfig) {
        if let Some(source) = self.source.clone() {
            self.playlists_loading = true;
            self.send(proxy, Command::Playlists(source));
        }
    }

    pub fn set_favorite(
        &mut self,
        source: Source,
        item: String,
        favorite: bool,
        proxy: &ProxyConfig,
    ) {
        if self.favorite_busy
            || !self
                .source
                .as_ref()
                .is_some_and(|current| current.same_identity(&source))
        {
            return;
        }
        self.set_item_favorite(&item, favorite);
        self.favorite_request = self.favorite_request.wrapping_add(1);
        self.favorite_busy = true;
        self.edit_error = None;
        self.send(
            proxy,
            Command::Favorite {
                source,
                request: self.favorite_request,
                item,
                favorite,
            },
        );
    }

    fn set_item_favorite(&mut self, id: &str, favorite: bool) {
        fn update(item: &mut Item, id: &str, favorite: bool) {
            if item.id == id {
                item.details.user_data.get_or_insert_default().is_favorite = Some(favorite);
            }
        }
        if let Some(item) = &mut self.album {
            update(item, id, favorite);
        }
        for item in &mut self.catalog.items {
            update(item, id, favorite);
        }
        for item in &mut self.playlists {
            update(item, id, favorite);
        }
        for item in &mut self.recent_items {
            update(item, id, favorite);
        }
        if let Some(rows) = &mut self.rows {
            match rows {
                Rows::Items { items, .. } => {
                    for item in items {
                        update(item, id, favorite);
                    }
                }
                Rows::Search(sections) => {
                    for (_, page) in sections {
                        for item in &mut page.items {
                            update(item, id, favorite);
                        }
                    }
                }
                Rows::Home {
                    recently_added,
                    recently_played,
                    frequently_played,
                    ..
                } => {
                    for item in recently_added
                        .items
                        .iter_mut()
                        .chain(&mut recently_played.items)
                        .chain(&mut frequently_played.items)
                    {
                        update(item, id, favorite);
                    }
                }
                Rows::Libraries(_) => {}
            }
        }
    }

    pub fn edit(&mut self, source: Source, edit: PlaylistEdit, proxy: &ProxyConfig) {
        if !self
            .source
            .as_ref()
            .is_some_and(|current| current.same_identity(&source))
            || self.edit_busy
        {
            return;
        }
        self.edit_previous = Some(self.view.clone());
        self.edit_rows = self.rows.clone();
        self.edit_deleted = None;
        match &edit {
            PlaylistEdit::Rename { id, name } => {
                if self.view.context_id() == Some(id)
                    && let View::Catalog { name: shown, .. } = &mut self.view
                {
                    *shown = name.clone();
                }
            }
            PlaylistEdit::Delete { id } => self.edit_deleted = Some(id.clone()),
            PlaylistEdit::Remove { id, entries } if self.view.context_id() == Some(id) => {
                if let Some(Rows::Items { items, total, .. }) = &mut self.rows {
                    let before = items.len();
                    items.retain(|item| {
                        item.details
                            .playlist_item_id
                            .as_ref()
                            .is_none_or(|entry| !entries.contains(entry))
                    });
                    *total = total.saturating_sub((before - items.len()) as u32);
                }
            }
            PlaylistEdit::Move { id, entry, index } if self.view.context_id() == Some(id) => {
                if let Some(Rows::Items { items, start, .. }) = &mut self.rows
                    && let Some(old) = items
                        .iter()
                        .position(|item| item.details.playlist_item_id.as_ref() == Some(entry))
                    && let Some(next) = index
                        .checked_sub(*start)
                        .map(|index| index as usize)
                        .filter(|index| *index < items.len())
                {
                    let item = items.remove(old);
                    items.insert(next, item);
                }
            }
            _ => {}
        }
        self.edit_request = self.edit_request.wrapping_add(1);
        self.edit_busy = true;
        self.edit_error = None;
        self.advance();
        self.edit_generation = self.generation.load(Ordering::SeqCst);
        self.send(
            proxy,
            Command::Edit {
                source,
                request: self.edit_request,
                edit,
            },
        );
    }

    pub fn select(&mut self, provider: Provider, proxy: &ProxyConfig) {
        self.selection_changed = true;
        self.provider = provider;
        self.send(proxy, Command::Select(provider));
    }

    pub fn search_all(&mut self, term: String, kind: Option<Kind>, proxy: &ProxyConfig) {
        if term.trim().is_empty() {
            self.clear_combined_search(term);
            return;
        }
        self.combined_search.request = self.combined_search.request.wrapping_add(1);
        self.combined_search.term = term.trim().to_owned();
        self.combined_search.kind = kind;
        self.combined_search.waiting_for_accounts = self.servers.is_empty();
        self.combined_search.sources = self
            .servers
            .iter()
            .cloned()
            .map(|source| CombinedSearchSource {
                source,
                sections: None,
                error: None,
                loading: true,
            })
            .collect();
        self.send(
            proxy,
            Command::SearchAll {
                request: self.combined_search.request,
                sources: self.servers.clone(),
                term: self.combined_search.term.clone(),
                kind,
            },
        );
    }

    pub fn clear_combined_search(&mut self, term: String) {
        self.combined_search.request = self.combined_search.request.wrapping_add(1);
        self.combined_search.term = term;
        self.combined_search.kind = None;
        self.combined_search.waiting_for_accounts = false;
        self.combined_search.sources.clear();
    }

    pub fn load_all_home(&mut self, force: bool, proxy: &ProxyConfig) {
        let unchanged = self.combined_home.sources.len() == self.servers.len()
            && self
                .combined_home
                .sources
                .iter()
                .zip(&self.servers)
                .all(|(entry, source)| entry.source.same_identity(source));
        if !force
            && unchanged
            && (self.servers.is_empty() || !self.combined_home.sources.is_empty())
        {
            return;
        }

        self.combined_home.request = self.combined_home.request.wrapping_add(1);
        self.combined_home.sources = self
            .servers
            .iter()
            .cloned()
            .map(|source| {
                let previous = self
                    .combined_home
                    .sources
                    .iter()
                    .find(|entry| entry.source.same_identity(&source));
                CombinedHomeSource {
                    source,
                    rows: previous.and_then(|entry| entry.rows.clone()),
                    error: None,
                    loading: true,
                }
            })
            .collect();
        self.send(
            proxy,
            Command::HomeAll {
                request: self.combined_home.request,
                sources: self.servers.clone(),
            },
        );
    }

    pub fn load_all_library(&mut self, kind: Kind, force: bool, proxy: &ProxyConfig) {
        let unchanged = self.combined_library.kind == kind
            && self.combined_library.sources.len() == self.servers.len()
            && self
                .combined_library
                .sources
                .iter()
                .zip(&self.servers)
                .all(|(entry, source)| entry.source.same_identity(source));
        if !force
            && unchanged
            && (self.servers.is_empty() || !self.combined_library.sources.is_empty())
        {
            return;
        }

        let same_kind = self.combined_library.kind == kind;
        self.combined_library.request = self.combined_library.request.wrapping_add(1);
        self.combined_library.kind = kind;
        self.combined_library.sources = self
            .servers
            .iter()
            .cloned()
            .map(|source| {
                let previous = same_kind.then(|| {
                    self.combined_library
                        .sources
                        .iter()
                        .find(|entry| entry.source.same_identity(&source))
                });
                CombinedLibrarySource {
                    source,
                    items: previous.flatten().and_then(|entry| entry.items.clone()),
                    error: None,
                    loading: true,
                }
            })
            .collect();
        self.send(
            proxy,
            Command::LibraryAll {
                request: self.combined_library.request,
                sources: self.servers.clone(),
                kind,
            },
        );
    }

    pub fn open_source_view(&mut self, source: Source, view: View, proxy: &ProxyConfig) {
        if !self
            .servers
            .iter()
            .any(|saved| saved.same_identity(&source))
        {
            return;
        }
        if self
            .source
            .as_ref()
            .is_some_and(|active| active.same_identity(&source))
        {
            self.browse(view, 0, proxy);
        } else {
            self.activation_view = Some(view);
            self.activate_server(source.id, proxy);
        }
    }

    pub fn connect(&mut self, proxy: &ProxyConfig) {
        self.advance();
        self.busy = true;
        self.send(proxy, Command::Begin(self.server_input.clone()));
    }

    pub fn cancel(&mut self, proxy: &ProxyConfig) {
        self.advance();
        self.busy = false;
        self.send(proxy, Command::Cancel);
    }

    pub fn sign_out(&mut self, proxy: &ProxyConfig) {
        self.clear_recent();
        self.catalog_generation.fetch_add(1, Ordering::SeqCst);
        self.catalog = Catalog::default();
        self.libraries.clear();
        self.playlists.clear();
        self.report_error = None;
        self.playlists_loading = false;
        self.playlists_error = None;
        self.edit_busy = false;
        self.edit_error = None;
        self.favorite_busy = false;
        self.album = None;
        self.advance();
        self.rows = None;
        self.album_grid = None;
        self.view = View::Libraries;
        self.history = vec![(View::Libraries, 0)];
        self.history_index = 0;
        self.search_input.clear();
        self.search_typed_at = None;
        self.busy = true;
        self.send(proxy, Command::SignOut);
    }

    pub fn load_recent(&mut self, reload: bool, proxy: &ProxyConfig) {
        if self.recent_loading {
            return;
        }
        let Some(source) = self.source.clone() else {
            return;
        };
        let start = if reload {
            0
        } else {
            self.recent_items.len() as u32
        };
        if !reload && self.recent_loaded_once && start >= self.recent_total {
            return;
        }
        self.recent_request = self.recent_request.wrapping_add(1);
        self.recent_loading = true;
        self.recent_error = None;
        self.send(
            proxy,
            Command::Recent {
                source,
                request: self.recent_request,
                start,
            },
        );
    }

    fn clear_recent(&mut self) {
        self.recent_request = self.recent_request.wrapping_add(1);
        self.recent_items.clear();
        self.recent_total = 0;
        self.recent_loading = false;
        self.recent_loaded_once = false;
        self.recent_error = None;
    }

    pub fn rename_server(&mut self, id: String, nickname: String, proxy: &ProxyConfig) {
        let nickname = nickname.trim();
        if !nickname.is_empty()
            && let Some(mut source) = self.servers.iter().find(|source| source.id == id).cloned()
        {
            source.nickname = nickname.to_owned();
            if self.source.as_ref().is_some_and(|active| active.id == id) {
                self.source = Some(source.clone());
            }
            if let Some(saved) = self.servers.iter_mut().find(|saved| saved.id == id) {
                *saved = source.clone();
            }
            self.send(proxy, Command::RenameServer(source));
        }
    }

    fn reset_for_server_switch(&mut self) {
        self.clear_recent();
        self.rows = None;
        self.album_grid = None;
        self.catalog_generation.fetch_add(1, Ordering::SeqCst);
        self.catalog = Catalog::default();
        self.libraries.clear();
        self.playlists.clear();
        self.playlists_loading = false;
        self.favorite_busy = false;
        self.album = None;
        self.view = View::Libraries;
        self.history = vec![(View::Libraries, 0)];
        self.history_index = 0;
        self.busy = true;
    }

    pub fn activate_server(&mut self, id: String, proxy: &ProxyConfig) {
        if self.servers.iter().any(|server| server.id == id) {
            self.advance();
            self.reset_for_server_switch();
            self.send(proxy, Command::ActivateServer(id));
        }
    }

    pub fn remove_server(&mut self, id: String, proxy: &ProxyConfig) {
        if self.source.as_ref().is_some_and(|source| source.id == id) {
            self.advance();
            self.reset_for_server_switch();
        }
        self.send(proxy, Command::RemoveServer(id));
    }

    pub fn select_catalog(&mut self, library: MusicLibrary, proxy: &ProxyConfig) {
        self.catalog_generation.fetch_add(1, Ordering::SeqCst);
        let kind = self.catalog.kind;
        self.catalog = Catalog {
            kind,
            library: Some(library),
            busy: true,
            ..Catalog::default()
        };
        self.request_catalog_page(0, proxy);
    }

    fn request_catalog_page(&self, start: u32, proxy: &ProxyConfig) {
        if let (Some(tx), Some(library)) = (&self.tx, &self.catalog.library) {
            let _ = tx.send(Job {
                catalog_request: Some(self.catalog_generation.load(Ordering::SeqCst)),
                generation: self.generation.load(Ordering::SeqCst),
                proxy: proxy.clone(),
                command: Command::Browse {
                    view: if self.catalog.kind == Kind::Album {
                        View::Albums {
                            library_id: library.id.clone(),
                            name: library.name.clone(),
                        }
                    } else {
                        View::Catalog {
                            query: Query::Shelf {
                                library: library.id.clone(),
                                kind: self.catalog.kind,
                            },
                            name: format!("{:?}s", self.catalog.kind),
                        }
                    },
                    start,
                },
            });
        }
    }

    pub fn set_shelf(&mut self, kind: Kind, proxy: &ProxyConfig) {
        self.catalog.kind = kind;
        if let Some(library) = self.catalog.library.clone() {
            self.select_catalog(library, proxy);
        }
    }

    pub fn navigate_history(&mut self, back: bool, proxy: &ProxyConfig) {
        let next = if back {
            self.history_index.checked_sub(1)
        } else {
            self.history_index
                .checked_add(1)
                .filter(|next| *next < self.history.len())
        };
        if let Some(next) = next {
            self.history_index = next;
            let (view, start) = self.history[next].clone();
            self.load_view(view, start, proxy);
        }
    }

    pub fn browse(&mut self, view: View, start: u32, proxy: &ProxyConfig) {
        if self.view != view || self.start != start {
            self.history.truncate(self.history_index + 1);
            self.history.push((view.clone(), start));
            self.history_index = self.history.len() - 1;
        }
        self.load_view(view, start, proxy);
    }

    fn load_view(&mut self, view: View, start: u32, proxy: &ProxyConfig) {
        let start = if view.appends_pages() { 0 } else { start };
        self.pending_page_start = None;
        self.play_album = None;
        if let View::Search { kind, .. } = &view {
            self.search_kind = *kind;
        }
        let library_id = match &view {
            View::Albums { library_id, .. } | View::Tracks { library_id, .. } => Some(library_id),
            _ => None,
        };
        if let Some(id) = library_id
            && self.catalog.library.as_ref().map(|library| &library.id) != Some(id)
            && let Some(library) = self
                .libraries
                .iter()
                .find(|library| &library.id == id)
                .cloned()
        {
            self.select_catalog(library, proxy);
        }
        let same = self.view == view && self.start == start;
        if let Some(album_id) = view.context_id() {
            if self.view.context_id() != Some(album_id) {
                self.album = self
                    .catalog
                    .items
                    .iter()
                    .find(|item| item.id == album_id)
                    .cloned()
                    .or_else(|| {
                        self.rows.as_ref().and_then(|rows| match rows {
                            Rows::Items { items, .. } => {
                                items.iter().find(|item| item.id == album_id).cloned()
                            }
                            Rows::Search(sections) => sections
                                .iter()
                                .flat_map(|(_, page)| &page.items)
                                .find(|item| item.id == album_id)
                                .cloned(),
                            Rows::Home {
                                recently_added,
                                recently_played,
                                frequently_played,
                                ..
                            } => recently_added
                                .items
                                .iter()
                                .chain(&recently_played.items)
                                .chain(&frequently_played.items)
                                .find(|item| item.id == album_id)
                                .cloned(),
                            _ => None,
                        })
                    });
            }
        } else {
            self.album = None;
        }
        let restored_grid = self.album_grid.take_if(|grid| {
            !same
                && grid.view == view
                && self
                    .source
                    .as_ref()
                    .is_some_and(|source| source.same_identity(&grid.source))
        });
        if !same
            && matches!(self.view, View::Albums { .. })
            && let Some(source) = self.source.clone()
            && let Some(rows @ Rows::Items { start: 0, .. }) = self.rows.take()
        {
            self.album_grid = Some(AlbumGrid {
                source,
                view: self.view.clone(),
                rows,
                filter: std::mem::take(&mut self.filter),
                cached: self.cached,
            });
        }
        self.advance();
        if !same {
            self.rows = None;
            self.filter.clear();
        }
        self.view = view.clone();
        self.start = start;
        if let Some(grid) = restored_grid {
            self.rows = Some(grid.rows);
            self.filter = grid.filter;
            self.cached = grid.cached;
            self.busy = false;
            self.data_revision = self.data_revision.wrapping_add(1);
            return;
        }
        self.busy = !matches!(&view, View::Settings)
            && !matches!(&view, View::Search { term, .. } if term.is_empty());
        if self.busy {
            self.send(proxy, Command::Browse { view, start });
        }
    }

    fn load_more_page(&mut self, view: View, expected: u32, proxy: &ProxyConfig) {
        if self.busy || self.view != view || !view.appends_pages() {
            return;
        }
        let Some(Rows::Items {
            items,
            start: 0,
            total,
        }) = &self.rows
        else {
            return;
        };
        if items.len() != expected as usize || expected >= *total {
            return;
        }
        self.advance();
        self.pending_page_start = Some(expected);
        self.busy = true;
        self.send(
            proxy,
            Command::Browse {
                view,
                start: expected,
            },
        );
    }

    fn clear_challenge(&mut self) {
        self.code = None;
        self.poll_at = None;
        self.expires = None;
    }
    fn advance(&mut self) {
        self.cache_bypass_generation = None;
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.pending_page_start = None;
        self.error = None;
        self.clear_challenge();
    }
    fn send(&self, proxy: &ProxyConfig, command: Command) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Job {
                catalog_request: None,
                generation: self.generation.load(Ordering::SeqCst),
                proxy: proxy.clone(),
                command,
            });
        }
    }
}

#[derive(Clone, Debug)]
pub enum BrowserAction {
    CancelDownload,
    Download {
        source: Source,
        operation: super::downloads::Operation,
    },
    Edit {
        source: Source,
        edit: PlaylistEdit,
    },
    Favorite {
        source: Source,
        item: String,
        favorite: bool,
    },
    Select(Provider),
    SelectAll,
    ServerInput(String),
    Filter(String),
    Connect,
    RenameServer {
        id: String,
        nickname: String,
    },
    ActivateServer(String),
    RemoveServer(String),
    Cancel,
    SignOut,
    Browse {
        view: View,
        start: u32,
    },
    LoadMorePage {
        source: Source,
        view: View,
        expected: u32,
    },
    LoadRecent {
        reload: bool,
    },
    Play(String),
    PlayShuffled(String),
    PlayItem {
        source: Source,
        item: Box<Item>,
        context: String,
        query: Option<Query>,
        index: Option<usize>,
    },
    PlayAlbum(View),
    PlayAlbumAt {
        source: Source,
        view: View,
    },
    PlayQueue(usize),
    Queue(String),
    EnqueueItem {
        source: Source,
        item: Box<Item>,
    },
    EnqueueItems {
        source: Source,
        items: Vec<Item>,
    },
    InsertManual {
        source: Source,
        expected: std::sync::Arc<Vec<Item>>,
        item: Box<Item>,
        to: usize,
    },
    EditManual {
        source: Source,
        expected: std::sync::Arc<Vec<Item>>,
        index: usize,
        to: Option<usize>,
    },
    RemoveManual {
        source: Source,
        expected: std::sync::Arc<Vec<Item>>,
        indices: Vec<usize>,
    },
    PlayQueueContext {
        source: Source,
        view: View,
    },
    OpenQueueContext {
        source: Source,
        view: View,
    },
    PlayManual(usize),
    ClearQueue,
    Resume,
    SelectLibrary(String),
    OpenSettings,
    SelectCollection {
        source: Source,
        id: String,
    },
}

impl crate::app::App {
    pub(crate) fn play_offline_jellyfin(
        &mut self,
        source: Source,
        context: String,
        item: Item,
        tracks: Vec<Item>,
        index: usize,
    ) {
        self.replace_provider_continuation();
        self.prepare_jellyfin_playback();
        self.jellyfin_player.configure(crate::app::engine_config(
            &self.dirs,
            &self.settings,
            self.applied_jellyfin_proxy(),
            self.winamp.tap.clone(),
            self.winamp.eq.clone(),
            self.local_output.clone(),
        ));
        self.jellyfin_player
            .play_local(source, context, item, tracks, index);
    }

    pub(crate) fn apply_jellyfin_action(&mut self, action: BrowserAction) {
        match action {
            BrowserAction::CancelDownload => {
                if let Some(cancel) = self.jellyfin.download_cancel.take() {
                    cancel.notify_one();
                }
            }
            BrowserAction::Download { source, operation } => {
                if matches!(operation, super::downloads::Operation::RemoveAll)
                    && !self
                        .jellyfin
                        .source
                        .as_ref()
                        .is_some_and(|current| current.same_identity(&source))
                {
                    return;
                }
                if self.jellyfin.download_pending {
                    self.toast("Wait for the current Jellyfin download to finish.");
                } else if self.jellyfin.enabled {
                    let cancel = matches!(operation, super::downloads::Operation::Save { .. })
                        .then(|| Arc::new(tokio::sync::Notify::new()));
                    self.jellyfin.download_pending = true;
                    self.jellyfin.download_origin = cancel
                        .as_ref()
                        .map(|_| (source.clone(), self.jellyfin.view.clone()));
                    self.jellyfin.download_cancel = cancel.clone();
                    self.jellyfin.send(
                        &self.applied_jellyfin_proxy(),
                        Command::Download {
                            source,
                            operation,
                            cancel,
                        },
                    );
                }
            }
            BrowserAction::Edit { source, edit } => {
                self.jellyfin
                    .edit(source, edit, &self.applied_jellyfin_proxy())
            }
            BrowserAction::PlayAlbum(view) => {
                if view.is_tracks() {
                    let album_id = view.context_id().unwrap_or("tracks").to_owned();
                    self.jellyfin
                        .browse(view, 0, &self.applied_jellyfin_proxy());
                    self.jellyfin.play_album = Some(album_id);
                }
            }
            BrowserAction::PlayAlbumAt { source, view } => {
                if view.is_tracks() {
                    let album_id = view.context_id().unwrap_or("tracks").to_owned();
                    self.jellyfin
                        .open_source_view(source, view, &self.applied_jellyfin_proxy());
                    self.jellyfin.play_album = Some(album_id);
                }
            }
            BrowserAction::SelectCollection { source, id } => {
                if self
                    .jellyfin
                    .source
                    .as_ref()
                    .is_some_and(|current| current.same_identity(&source))
                {
                    self.select_provider(Provider::Jellyfin);
                    self.apply_jellyfin_action(BrowserAction::SelectLibrary(id));
                }
            }
            BrowserAction::SelectLibrary(id) => {
                if let Some(library) = self
                    .jellyfin
                    .libraries
                    .iter()
                    .find(|library| library.id == id)
                    .cloned()
                {
                    self.jellyfin.browse(
                        View::Albums {
                            library_id: library.id,
                            name: library.name,
                        },
                        0,
                        &self.applied_jellyfin_proxy(),
                    );
                }
            }
            BrowserAction::Select(provider) => self.select_provider(provider),
            BrowserAction::SelectAll => {
                let catalog_page = match self.selected_provider() {
                    Provider::Spotify if matches!(self.page(), crate::model::Page::Search) => {
                        crate::provider::CatalogPage::Search
                    }
                    Provider::Spotify if matches!(self.page(), crate::model::Page::Home) => {
                        crate::provider::CatalogPage::Home
                    }
                    Provider::Jellyfin if matches!(self.jellyfin.view, View::Search { .. }) => {
                        crate::provider::CatalogPage::Search
                    }
                    Provider::Jellyfin if matches!(self.jellyfin.view, View::Libraries) => {
                        crate::provider::CatalogPage::Home
                    }
                    _ => crate::provider::CatalogPage::Home,
                };
                let query = self.global_search_presentation().query;
                self.catalog_return = None;
                self.catalog_forward = None;
                self.set_catalog_scope(crate::provider::CatalogScope::All);
                self.catalog_page = catalog_page;
                self.search.query = query.clone();
                self.jellyfin.search_input = query.clone();
                if catalog_page == crate::provider::CatalogPage::Search && !query.trim().is_empty()
                {
                    self.run_search(query.trim().to_owned());
                    if matches!(
                        self.search.filter,
                        crate::model::SearchFilter::Podcasts | crate::model::SearchFilter::Episodes
                    ) {
                        self.jellyfin.clear_combined_search(query);
                    } else {
                        self.jellyfin.search_all(
                            query,
                            self.jellyfin.search_kind,
                            &self.applied_jellyfin_proxy(),
                        );
                    }
                }
                if catalog_page == crate::provider::CatalogPage::Home {
                    self.ensure_combined_home_loaded(false);
                }
            }
            BrowserAction::OpenSettings => {
                self.select_provider(Provider::Jellyfin);
                self.jellyfin
                    .browse(View::Settings, 0, &self.applied_jellyfin_proxy());
            }
            BrowserAction::ServerInput(value) => self.jellyfin.server_input = value,
            BrowserAction::RenameServer { id, nickname } => {
                self.jellyfin
                    .rename_server(id, nickname, &self.applied_jellyfin_proxy())
            }
            BrowserAction::ActivateServer(id) => {
                let switching = self
                    .jellyfin
                    .source
                    .as_ref()
                    .is_some_and(|source| source.id != id)
                    && self.jellyfin.servers.iter().any(|source| source.id == id);
                if switching {
                    self.stop_jellyfin_playback();
                }
                self.jellyfin
                    .activate_server(id, &self.applied_jellyfin_proxy());
            }
            BrowserAction::RemoveServer(id) => {
                if self
                    .jellyfin
                    .source
                    .as_ref()
                    .is_some_and(|source| source.id == id)
                {
                    self.stop_jellyfin_playback();
                }
                self.jellyfin
                    .remove_server(id, &self.applied_jellyfin_proxy());
            }
            BrowserAction::Filter(value) => self.jellyfin.filter = value,
            BrowserAction::Connect => {
                self.jellyfin.connect(&self.applied_jellyfin_proxy());
            }
            BrowserAction::Cancel => self.jellyfin.cancel(&self.applied_jellyfin_proxy()),
            BrowserAction::SignOut => {
                self.stop_jellyfin_playback();
                self.jellyfin.sign_out(&self.applied_jellyfin_proxy());
            }
            BrowserAction::PlayItem {
                source,
                item,
                context,
                query,
                index,
            } => {
                if !self
                    .jellyfin
                    .servers
                    .iter()
                    .any(|saved| saved.same_identity(&source))
                {
                    return;
                }
                self.replace_provider_continuation();
                self.prepare_jellyfin_playback();
                self.jellyfin_player.configure(crate::app::engine_config(
                    &self.dirs,
                    &self.settings,
                    self.applied_jellyfin_proxy(),
                    self.winamp.tap.clone(),
                    self.winamp.eq.clone(),
                    self.local_output.clone(),
                ));
                self.jellyfin_player
                    .play_catalog(source, context, *item, query, index);
            }
            BrowserAction::Play(id) => {
                let (
                    Some(source),
                    View::Tracks { album_id, .. },
                    Some(Rows::Items {
                        items,
                        start,
                        total,
                    }),
                ) = (
                    &self.jellyfin.source,
                    &self.jellyfin.view,
                    &self.jellyfin.rows,
                )
                else {
                    return;
                };
                let Some(index) = items.iter().position(|item| item.id == id) else {
                    return;
                };
                let item = items[index].clone();
                let album_id = album_id.clone();
                let source = source.clone();
                let tracks = (*start == 0 && items.len() as u32 == *total).then(|| items.clone());
                self.replace_provider_continuation();
                self.prepare_jellyfin_playback();
                self.jellyfin_player.configure(crate::app::engine_config(
                    &self.dirs,
                    &self.settings,
                    self.applied_jellyfin_proxy(),
                    self.winamp.tap.clone(),
                    self.winamp.eq.clone(),
                    self.local_output.clone(),
                ));
                if let Some(tracks) = tracks {
                    self.jellyfin_player
                        .play_at(source, album_id, item, Some(tracks), Some(index));
                } else {
                    self.jellyfin_player.play(source, album_id, item, None);
                }
            }
            BrowserAction::PlayShuffled(id) => {
                self.jellyfin_player.set_shuffle(true);
                self.apply_jellyfin_action(BrowserAction::Play(id));
            }
            BrowserAction::PlayQueue(index) => {
                self.prepare_jellyfin_playback();
                self.jellyfin_player.play_index(index);
            }
            BrowserAction::EditManual {
                source,
                expected,
                index,
                to,
            } => self
                .jellyfin_player
                .edit_manual(&source, &expected, index, to),
            BrowserAction::RemoveManual {
                source,
                expected,
                indices,
            } => {
                self.jellyfin_player
                    .remove_manual(&source, &expected, &indices);
            }
            BrowserAction::PlayQueueContext { source, view } => {
                if self
                    .jellyfin
                    .source
                    .as_ref()
                    .is_some_and(|current| current.same_identity(&source))
                {
                    self.apply_jellyfin_action(BrowserAction::PlayAlbum(view));
                }
            }
            BrowserAction::OpenQueueContext { source, view } => {
                if self
                    .jellyfin
                    .source
                    .as_ref()
                    .is_some_and(|current| current.same_identity(&source))
                {
                    self.select_provider(Provider::Jellyfin);
                    self.jellyfin
                        .browse(view, 0, &self.applied_jellyfin_proxy());
                }
            }
            BrowserAction::EnqueueItem { source, item } => {
                let foreign = self
                    .playback_provider()
                    .is_some_and(|provider| provider != Provider::Jellyfin)
                    || self
                        .jellyfin_player
                        .context()
                        .is_some_and(|(playing, _)| !playing.same_identity(&source));
                if foreign || !self.mixed_queue.is_empty() {
                    self.enqueue_mixed(crate::provider::ProviderQueueItem::jellyfin(
                        &source, *item,
                    ));
                } else {
                    self.jellyfin_player.enqueue(&source, *item)
                }
            }
            BrowserAction::EnqueueItems { source, items } => {
                let foreign = self
                    .playback_provider()
                    .is_some_and(|provider| provider != Provider::Jellyfin)
                    || self
                        .jellyfin_player
                        .context()
                        .is_some_and(|(playing, _)| !playing.same_identity(&source));
                if foreign || !self.mixed_queue.is_empty() {
                    self.activate_mixed_queue();
                    self.enqueue_mixed_all(
                        items
                            .into_iter()
                            .map(|item| crate::provider::ProviderQueueItem::jellyfin(&source, item))
                            .collect(),
                    );
                } else {
                    self.jellyfin_player.enqueue_all(&source, items)
                }
            }
            BrowserAction::Favorite {
                source,
                item,
                favorite,
            } => self
                .jellyfin
                .set_favorite(source, item, favorite, &self.applied_jellyfin_proxy()),
            BrowserAction::InsertManual {
                source,
                expected,
                item,
                to,
            } => self
                .jellyfin_player
                .insert_manual(&source, &expected, *item, to),
            BrowserAction::Queue(id) => {
                if let Some(source) = self.jellyfin.source.clone() {
                    let item = match &self.jellyfin.rows {
                        Some(Rows::Items { items, .. }) if self.jellyfin.view.is_tracks() => {
                            items.iter().find(|item| item.id == id)
                        }
                        Some(Rows::Search(sections)) => sections
                            .iter()
                            .filter(|(kind, _)| *kind == Kind::Song)
                            .flat_map(|(_, page)| &page.items)
                            .find(|item| item.id == id),
                        _ => None,
                    };
                    if let Some(item) = item.cloned() {
                        self.apply_jellyfin_action(BrowserAction::EnqueueItem {
                            source,
                            item: Box::new(item),
                        });
                    }
                }
            }
            BrowserAction::PlayManual(index) => {
                self.prepare_jellyfin_playback();
                self.jellyfin_player.play_queued(index);
            }
            BrowserAction::ClearQueue => self.jellyfin_player.clear_queue(),
            BrowserAction::Resume => {
                self.prepare_jellyfin_playback();
                self.jellyfin_player.resume();
            }
            BrowserAction::Browse { view, start } => {
                self.jellyfin
                    .browse(view, start, &self.applied_jellyfin_proxy())
            }
            BrowserAction::LoadMorePage {
                source,
                view,
                expected,
            } => {
                if self.jellyfin_selected()
                    && self
                        .jellyfin
                        .source
                        .as_ref()
                        .is_some_and(|current| current.same_identity(&source))
                {
                    self.jellyfin
                        .load_more_page(view, expected, &self.applied_jellyfin_proxy());
                }
            }
            BrowserAction::LoadRecent { reload } => self
                .jellyfin
                .load_recent(reload, &self.applied_jellyfin_proxy()),
        }
    }
}

#[cfg(any(test, feature = "demo"))]
impl Browser {
    pub fn demo(&mut self, page: &str) {
        self.enabled = true;
        self.initialized = true;
        self.provider = Provider::Jellyfin;
        self.busy = false;
        self.error = None;
        self.code = None;
        self.server_input = "https://music.example/jellyfin/".into();
        self.source = Some(Source {
            id: "0123456789abcdef0123456789abcdef".into(),
            nickname: "Music server".into(),
            server_url: self.server_input.clone(),
            server_id: "server1".into(),
            user_id: "user1".into(),
            device_id: "device1".into(),
        });
        self.servers = self.source.clone().into_iter().collect();
        self.view = View::Libraries;
        self.album = None;
        self.rows = Some(Rows::Libraries(vec![
            MusicLibrary {
                id: "music1".into(),
                name: "My music".into(),
                collection_type: Some("music".into()),
                image_tags: None,
            },
            MusicLibrary {
                id: "music2".into(),
                name: "DJ collection".into(),
                collection_type: Some("music".into()),
                image_tags: None,
            },
        ]));
        if let Some(Rows::Libraries(libraries)) = &self.rows {
            self.libraries = libraries.clone();
        }
        if page == "jellyfin-settings" {
            self.view = View::Settings;
        } else if page == "jellyfin-connect" || page == "jellyfin-approval" {
            self.source = None;
            self.rows = None;
            if page == "jellyfin-approval" {
                self.code = Some("123456".into());
                self.busy = true;
            }
        } else if matches!(
            page,
            "jellyfin-albums"
                | "jellyfin-tracks"
                | "jellyfin-multi-disc"
                | "jellyfin-error"
                | "jellyfin-search"
                | "jellyfin-artists"
                | "jellyfin-playlists"
                | "jellyfin-playlist"
                | "jellyfin-artist"
                | "jellyfin-history"
        ) {
            self.view = View::Albums {
                library_id: "music1".into(),
                name: "My music".into(),
            };
            let names = [
                "Fragments",
                "Mordechai",
                "All Melody",
                "Promises",
                "Immunity",
                "There Is Love in You",
            ];
            let items: Vec<_> = names
                .iter()
                .enumerate()
                .map(|(i, name)| super::Item {
                    details: Default::default(),
                    id: format!("album{i}"),
                    name: Some((*name).into()),
                    album: None,
                    album_id: None,
                    artists: vec!["Your collection".into()],
                    artist_items: Vec::new(),
                    run_time_ticks: None,
                    index_number: None,
                    parent_index_number: None,
                    container: None,
                    media_streams: None,
                    media_sources: None,
                    image_tags: Some(std::collections::HashMap::from([(
                        "Primary".into(),
                        Some("fixture-v1".into()),
                    )])),
                    album_primary_image_tag: None,
                })
                .collect();
            self.catalog.library = self.libraries.first().cloned();
            self.catalog.items = items.clone();
            self.rows = Some(Rows::Items {
                items,
                start: 0,
                total: 6,
            });
            if page == "jellyfin-error" {
                self.cached = true;
                self.error = Some("Could not reach the Jellyfin server.".into());
            }
            if matches!(
                page,
                "jellyfin-tracks"
                    | "jellyfin-multi-disc"
                    | "jellyfin-search"
                    | "jellyfin-playlist"
                    | "jellyfin-history"
            ) {
                self.album = self.catalog.items.first().cloned();
                self.view = View::Tracks {
                    library_id: "music1".into(),
                    library_name: "My music".into(),
                    album_id: "album0".into(),
                    name: "Fragments".into(),
                };
                let items = [
                    "Rosewood", "Otomo", "Shadows", "Tides", "Closer", "From You",
                ]
                .iter()
                .enumerate()
                .map(|(i, name)| {
                    let multi_disc = page == "jellyfin-multi-disc";
                    let disc = if multi_disc && i >= 3 { 2 } else { 1 };
                    let track = if multi_disc { i % 3 + 1 } else { i + 1 };
                    super::Item {
                        details: Default::default(),
                        id: format!("track{i}"),
                        name: Some((*name).into()),
                        album: Some("Fragments".into()),
                        album_id: Some("album0".into()),
                        artists: vec!["Bonobo".into()],
                        artist_items: vec![super::ArtistItem {
                            id: "artist1".into(),
                            name: Some("Bonobo".into()),
                        }],
                        run_time_ticks: Some(2_400_000_000),
                        index_number: Some(track as u32),
                        parent_index_number: Some(disc),
                        container: None,
                        media_streams: None,
                        media_sources: None,
                        image_tags: Default::default(),
                        album_primary_image_tag: Some("fixture-v1".into()),
                    }
                })
                .collect();
                self.rows = Some(Rows::Items {
                    items,
                    start: 0,
                    total: 6,
                });
            }
        }
        if page == "jellyfin-search" {
            let songs = match self.rows.take() {
                Some(Rows::Items { items, .. }) => items,
                _ => Vec::new(),
            };
            let albums = self.catalog.items.clone();
            self.search_input = "Bonobo".into();
            self.view = View::Search {
                library: None,
                term: "Bonobo".into(),
                kind: None,
            };
            self.rows = Some(Rows::Search(vec![
                (
                    Kind::Song,
                    super::Page {
                        total_record_count: songs.len() as u32,
                        start_index: 0,
                        items: songs,
                    },
                ),
                (
                    Kind::Album,
                    super::Page {
                        total_record_count: albums.len() as u32,
                        start_index: 0,
                        items: albums,
                    },
                ),
            ]));
        }
        if matches!(page, "jellyfin-artists" | "jellyfin-playlists") {
            let kind = if page == "jellyfin-artists" {
                Kind::Artist
            } else {
                Kind::Playlist
            };
            self.catalog.kind = kind;
            for (index, item) in self.catalog.items.iter_mut().enumerate() {
                item.details.kind = Some(kind.item_type().into());
                if kind == Kind::Artist {
                    item.name = Some(
                        [
                            "Bonobo",
                            "Khruangbin",
                            "Nils Frahm",
                            "Floating Points",
                            "Jon Hopkins",
                            "Four Tet",
                        ][index % 6]
                            .into(),
                    );
                }
            }
            self.view = View::Catalog {
                query: Query::Shelf {
                    library: "music1".into(),
                    kind,
                },
                name: if kind == Kind::Artist {
                    "Artists".into()
                } else {
                    "Playlists".into()
                },
            };
            self.rows = Some(Rows::Items {
                items: self.catalog.items.clone(),
                start: 0,
                total: self.catalog.items.len() as u32,
            });
        }
        if page == "jellyfin-playlist" {
            self.view = View::Catalog {
                query: Query::PlaylistSongs {
                    playlist: "playlist1".into(),
                },
                name: "Late night focus".into(),
            };
            if let Some(Rows::Items { items, .. }) = &mut self.rows {
                for (index, item) in items.iter_mut().enumerate() {
                    item.details.playlist_item_id = Some(format!("entry{index}"));
                }
                items[1].id = items[0].id.clone();
            }
        }
        if page == "jellyfin-history" {
            self.view = View::Catalog {
                query: Query::History {
                    library: "music1".into(),
                },
                name: "Recently played".into(),
            };
        }
        if page == "jellyfin-artist" {
            let mut artist = self.catalog.items[0].clone();
            artist.id = "artist1".into();
            artist.name = Some("Bonobo".into());
            artist.artists.clear();
            artist.details.overview = Some(concat!(
                "This sample biography shows how a Jellyfin artist page displays the ",
                "description supplied by your music library. It can include several ",
                "paragraphs about the artist's recordings, performances, and collaborations.\n\n",
                "The full biography is available here, above the artist's albums. ",
                "You can collapse it again whenever you're ready to browse the catalog."
            ).into());
            self.album = Some(artist);
            self.view = View::Catalog {
                query: Query::ArtistAlbums {
                    library: Some("music1".into()),
                    artist: "artist1".into(),
                },
                name: "Bonobo".into(),
            };
        }
        if page.starts_with("jellyfin") {
            self.history = vec![(View::Libraries, 0), (self.view.clone(), self.start)];
            self.history_index = 1;
        }
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        // Prevent an outstanding approval from publishing a saved account
        // after the browser has been destroyed.
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.catalog_generation.fetch_add(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> Browser {
        let dirs = AppDirs {
            config: PathBuf::new(),
            state: PathBuf::new(),
            cache: PathBuf::new(),
        };
        let mut model = Browser::new(dirs, Waker::default(), false);
        model.demo("jellyfin-albums");
        model
    }

    #[test]
    fn detail_batches_append_and_live_data_replaces_the_cached_batch() {
        let mut model = model();
        model.demo("jellyfin-tracks");
        let view = model.view.clone();
        let item = |id: &str| -> Item {
            serde_json::from_value(serde_json::json!({"Id": id, "Name": id})).unwrap()
        };
        model.rows = Some(Rows::Items {
            items: vec![item("first")],
            start: 0,
            total: 2,
        });
        model.load_more_page(view.clone(), 1, &ProxyConfig::Off);
        assert!(model.busy);
        model.apply(
            Reply::Data {
                rows: Rows::Items {
                    items: vec![],
                    start: 1,
                    total: 2,
                },
                context_item: None,
                cached: true,
            },
            &ProxyConfig::Off,
        );
        assert!(
            model.busy,
            "an incomplete cached page must wait for the live reply"
        );
        for (cached, id) in [(true, "cached"), (false, "live")] {
            model.apply(
                Reply::Data {
                    rows: Rows::Items {
                        items: vec![item(id)],
                        start: 1,
                        total: 2,
                    },
                    context_item: None,
                    cached,
                },
                &ProxyConfig::Off,
            );
        }
        let Some(Rows::Items {
            items,
            start,
            total,
        }) = &model.rows
        else {
            panic!("missing rows")
        };
        assert_eq!((*start, *total), (0, 2));
        assert_eq!(
            items
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            ["first", "live"]
        );
        assert!(!model.busy);
        model.load_more_page(view, 1, &ProxyConfig::Off);
        assert!(!model.busy, "a stale action must not fetch another page");
    }

    #[test]
    fn library_album_pages_append_and_survive_back_navigation() {
        let mut model = model();
        let view = model.view.clone();
        let Some(Rows::Items { items, total, .. }) = &mut model.rows else {
            panic!("missing library albums");
        };
        let expected = items.len() as u32;
        *total = expected + 1;
        let first = items[0].id.clone();
        let mut last = items[0].clone();
        last.id = "next-page-album".into();
        let history = model.history.clone();

        model.load_more_page(view.clone(), expected, &ProxyConfig::Off);
        assert!(model.busy);
        model.apply(
            Reply::Error("Could not load the page".into()),
            &ProxyConfig::Off,
        );
        assert_eq!(model.history, history);
        assert!(
            matches!(&model.rows, Some(Rows::Items { items, .. }) if items.len() == expected as usize)
        );

        model.load_more_page(view.clone(), expected, &ProxyConfig::Off);
        model.apply(
            Reply::Data {
                rows: Rows::Items {
                    items: vec![last],
                    start: expected,
                    total: expected + 1,
                },
                context_item: None,
                cached: false,
            },
            &ProxyConfig::Off,
        );
        assert_eq!(model.history, history);
        assert!(!model.busy);
        model.browse(
            View::Tracks {
                library_id: "music1".into(),
                library_name: "My music".into(),
                album_id: first.clone(),
                name: "Fragments".into(),
            },
            0,
            &ProxyConfig::Off,
        );
        model.navigate_history(true, &ProxyConfig::Off);

        assert_eq!(model.view, view);
        assert!(!model.busy);
        assert!(
            matches!(&model.rows, Some(Rows::Items { items, start: 0, .. })
            if items.len() == expected as usize + 1 && items[0].id == first && items.last().unwrap().id == "next-page-album")
        );
    }

    #[test]
    fn connecting_another_account_discards_the_previous_album_grid() {
        let mut model = model();
        model.browse(View::Settings, 0, &ProxyConfig::Off);
        assert!(model.album_grid.is_some());

        let mut source = model.source.clone().unwrap();
        source.id = "other-source".into();
        source.user_id = "other-user".into();
        model.apply(Reply::Connected(source.clone()), &ProxyConfig::Off);

        assert_eq!(model.source, Some(source));
        assert!(model.album_grid.is_none());
        assert!(model.catalog.items.is_empty());
        assert!(model.libraries.is_empty());
        assert_eq!(model.history, [(View::Libraries, 0)]);
    }

    #[test]
    fn artist_catalog_reply_restores_full_hero_metadata() {
        let mut model = model();
        let artist: Item = serde_json::from_value(serde_json::json!({
            "Id": "artist1",
            "Name": "deadmau5",
            "Overview": "Artist biography",
            "ImageTags": {"Primary": "artist-image"}
        }))
        .unwrap();
        model.view = View::Catalog {
            query: Query::ArtistAlbums {
                library: Some("music1".into()),
                artist: "artist1".into(),
            },
            name: "deadmau5".into(),
        };
        model.apply(
            Reply::Data {
                rows: Rows::Items {
                    items: vec![],
                    start: 0,
                    total: 0,
                },
                context_item: Some(artist),
                cached: false,
            },
            &ProxyConfig::Off,
        );
        let hero = model.album.as_ref().expect("artist hero item");
        assert_eq!(hero.details.overview.as_deref(), Some("Artist biography"));
        assert_eq!(
            hero.image_tags
                .as_ref()
                .and_then(|tags| tags.get("Primary"))
                .and_then(Option::as_deref),
            Some("artist-image")
        );
    }

    #[test]
    fn recent_history_pages_append_and_ignore_stale_account_replies() {
        let mut model = model();
        let source = model.source.clone().unwrap();
        model.recent_request = 4;
        model.recent_loading = true;
        let item: Item = serde_json::from_value(serde_json::json!({
            "Id": "recent-song",
            "Name": "Recent song",
            "AlbumId": "album",
            "UserData": {"LastPlayedDate": "2026-10-19T12:00:00Z"}
        }))
        .unwrap();
        model.apply(
            Reply::Recent {
                request: 4,
                source: source.clone(),
                page: Page {
                    items: vec![item.clone()],
                    start_index: 0,
                    total_record_count: 2,
                },
            },
            &ProxyConfig::Off,
        );
        assert_eq!(model.recent_items, vec![item]);
        assert_eq!(model.recent_total, 2);
        assert!(model.recent_loaded_once);
        assert!(!model.recent_loading);

        let mut other = source.clone();
        other.id = "other-account".into();
        model.apply(
            Reply::Recent {
                request: 4,
                source: other,
                page: Page {
                    items: vec![],
                    start_index: 1,
                    total_record_count: 2,
                },
            },
            &ProxyConfig::Off,
        );
        assert_eq!(model.recent_items.len(), 1);

        let second: Item = serde_json::from_value(serde_json::json!({
            "Id": "second-song",
            "Name": "Second song"
        }))
        .unwrap();
        model.apply(
            Reply::Recent {
                request: 4,
                source,
                page: Page {
                    items: vec![second],
                    start_index: 1,
                    total_record_count: 2,
                },
            },
            &ProxyConfig::Off,
        );
        assert_eq!(model.recent_items.len(), 2);
        model.load_recent(true, &ProxyConfig::Off);
        assert!(model.recent_loading);
        assert_eq!(model.recent_items.len(), 2);
    }
    use std::path::PathBuf;

    #[test]
    fn old_saved_account_without_nickname_remains_readable() {
        let source: Source = serde_json::from_value(serde_json::json!({
            "id": "id",
            "server_url": "https://music.example/jellyfin/",
            "server_id": "server",
            "user_id": "user",
            "device_id": "device"
        }))
        .unwrap();
        assert!(source.nickname.is_empty());
    }

    #[test]
    fn old_search_scope_remains_readable_as_an_optional_collection() {
        let view: View = serde_json::from_value(serde_json::json!({
            "Search": {
                "library": "music1",
                "term": "BT",
                "kind": "Song"
            }
        }))
        .unwrap();
        assert!(matches!(
            view,
            View::Search {
                library: Some(library),
                term,
                kind: Some(Kind::Song),
            } if library == "music1" && term == "BT"
        ));

        let query: Query = serde_json::from_value(serde_json::json!({
            "Search": {
                "library": "music1",
                "term": "BT",
                "kind": "Song"
            }
        }))
        .unwrap();
        assert!(matches!(
            query,
            Query::Search {
                library: Some(library),
                term,
                kind: Kind::Song,
            } if library == "music1" && term == "BT"
        ));
    }

    #[test]
    fn source_identity_ignores_nickname_but_includes_account_and_server() {
        let mut source = Source {
            id: "saved-id".into(),
            nickname: "Living room".into(),
            server_url: "https://music.example/".into(),
            server_id: "server".into(),
            user_id: "user".into(),
            device_id: "device".into(),
        };
        let mut renamed = source.clone();
        renamed.nickname = "Upstairs".into();
        assert!(source.same_identity(&renamed));
        assert_ne!(source, renamed);
        renamed.user_id = "different-user".into();
        assert!(!source.same_identity(&renamed));
        source.server_url = "https://other.example/".into();
        assert!(!source.same_identity(&renamed));
    }

    #[test]
    fn favorite_changes_are_optimistic_and_failures_restore_the_item() {
        let mut model = model();
        model.demo("jellyfin-artist");
        let source = model.source.clone().unwrap();
        let (tx, jobs) = mpsc::channel();
        model.tx = Some(tx);
        model.set_favorite(source.clone(), "artist1".into(), true, &ProxyConfig::Off);
        assert_eq!(
            model
                .album
                .as_ref()
                .and_then(|item| item.details.user_data.as_ref())
                .and_then(|data| data.is_favorite),
            Some(true)
        );
        let request = model.favorite_request;
        assert!(matches!(
            jobs.try_recv().unwrap().command,
            Command::Favorite { item, favorite: true, .. } if item == "artist1"
        ));
        model.apply(
            Reply::Favorited {
                source,
                request,
                item: "artist1".into(),
                favorite: true,
                result: Err("Denied".into()),
            },
            &ProxyConfig::Off,
        );
        assert_eq!(
            model
                .album
                .as_ref()
                .and_then(|item| item.details.user_data.as_ref())
                .and_then(|data| data.is_favorite),
            Some(false)
        );
        assert!(!model.favorite_busy);
        assert_eq!(model.edit_error.as_deref(), Some("Denied"));
    }

    #[test]
    fn server_management_keeps_names_per_saved_account_and_activates_by_identity() {
        let mut model = model();
        let mut other = model.source.clone().unwrap();
        other.id = "fedcba9876543210fedcba9876543210".into();
        other.nickname = "Bedroom".into();
        model.servers.push(other.clone());
        let (tx, jobs) = mpsc::channel();
        model.tx = Some(tx);
        model.rename_server(other.id.clone(), "Upstairs".into(), &ProxyConfig::Off);
        assert_eq!(model.servers[1].nickname, "Upstairs");
        assert!(matches!(
            jobs.try_recv().unwrap().command,
            Command::RenameServer(_)
        ));
        model.activate_server(other.id.clone(), &ProxyConfig::Off);
        assert!(
            matches!(jobs.try_recv().unwrap().command, Command::ActivateServer(id) if id == other.id)
        );
    }

    #[test]
    fn adding_a_server_keeps_the_current_account_and_settings_page_while_approving() {
        let mut model = model();
        model.view = View::Settings;
        let source = model.source.clone();
        let rows = model.rows.clone();
        let (tx, jobs) = mpsc::channel();
        model.tx = Some(tx);
        model.server_input = "https://another.example/jellyfin".into();
        model.connect(&ProxyConfig::Off);
        assert_eq!(model.source, source);
        assert_eq!(
            model.rows.as_ref().map(|_| &model.view),
            Some(&View::Settings)
        );
        assert!(matches!(
            jobs.try_recv().unwrap().command,
            Command::Begin(_)
        ));
        assert!(rows.is_some());
    }

    #[test]
    fn provider_navigation_keeps_history_and_shelf_queries_independent() {
        let mut model = model();
        let (tx, jobs) = mpsc::channel();
        model.tx = Some(tx);
        model.set_shelf(Kind::Artist, &ProxyConfig::Off);
        assert!(matches!(
            jobs.try_recv().unwrap().command,
            Command::Browse {
                view: View::Catalog {
                    query: Query::Shelf {
                        kind: Kind::Artist,
                        ..
                    },
                    ..
                },
                start: 0
            }
        ));
        let search = View::Search {
            library: None,
            term: "BT".into(),
            kind: Some(Kind::Song),
        };
        model.browse(search.clone(), 100, &ProxyConfig::Off);
        let library = model.catalog.library.clone();
        model.browse(View::Settings, 0, &ProxyConfig::Off);
        assert!(!model.busy);
        model.navigate_history(true, &ProxyConfig::Off);
        assert_eq!(model.view, search);
        assert_eq!(model.start, 100);
        assert_eq!(model.catalog.library, library);
        assert_eq!(model.catalog.kind, Kind::Artist);
        model.browse(View::Libraries, 0, &ProxyConfig::Off);
        assert_eq!(model.history_index + 1, model.history.len());
    }

    #[test]
    fn playlist_edits_preserve_occurrences_restore_failed_changes_and_reject_stale_accounts() {
        let mut model = model();
        model.demo("jellyfin-playlist");
        let source = model.source.clone().unwrap();
        let original = match &model.rows {
            Some(Rows::Items { items, .. }) => items.clone(),
            _ => panic!("fixture tracks"),
        };
        model.edit(
            source.clone(),
            PlaylistEdit::Remove {
                id: "playlist1".into(),
                entries: vec!["entry1".into()],
            },
            &ProxyConfig::Off,
        );
        let request = model.edit_request;
        let Some(Rows::Items { items, .. }) = &model.rows else {
            panic!("tracks")
        };
        assert_eq!(items.len(), original.len() - 1);
        assert!(
            items
                .iter()
                .any(|item| item.details.playlist_item_id.as_deref() == Some("entry0"))
        );
        assert!(
            !items
                .iter()
                .any(|item| item.details.playlist_item_id.as_deref() == Some("entry1"))
        );
        let mut other = source.clone();
        other.user_id = "other".into();
        model.apply(
            Reply::Edited {
                source: other,
                request,
                result: Ok(None),
            },
            &ProxyConfig::Off,
        );
        assert!(model.edit_busy);
        model.apply(
            Reply::Edited {
                source: source.clone(),
                request,
                result: Err("Denied".into()),
            },
            &ProxyConfig::Off,
        );
        assert!(!model.edit_busy);
        assert_eq!(model.edit_error.as_deref(), Some("Denied"));
        let Some(Rows::Items { items, .. }) = &model.rows else {
            panic!("restored")
        };
        assert_eq!(*items, original);
        model.edit(
            source.clone(),
            PlaylistEdit::Rename {
                id: "playlist1".into(),
                name: "New name".into(),
            },
            &ProxyConfig::Off,
        );
        model.browse(View::Settings, 0, &ProxyConfig::Off);
        model.apply(
            Reply::Edited {
                source,
                request: model.edit_request,
                result: Err("Denied".into()),
            },
            &ProxyConfig::Off,
        );
        assert_eq!(model.view, View::Settings);
    }

    #[test]
    fn successful_playlist_edits_keep_optimistic_rows_through_cached_refreshes() {
        fn rows(model: &Browser) -> Vec<Item> {
            match &model.rows {
                Some(Rows::Items { items, .. }) => items.clone(),
                _ => panic!("playlist rows"),
            }
        }

        fn confirm(model: &mut Browser, source: Source, stale: Vec<Item>, expected: Vec<Item>) {
            model.apply(
                Reply::Edited {
                    source,
                    request: model.edit_request,
                    result: Ok(None),
                },
                &ProxyConfig::Off,
            );
            assert_eq!(rows(model), expected);
            assert!(model.busy);
            model.apply(
                Reply::Data {
                    rows: Rows::Items {
                        total: stale.len() as u32,
                        items: stale,
                        start: 0,
                    },
                    context_item: None,
                    cached: true,
                },
                &ProxyConfig::Off,
            );
            assert_eq!(rows(model), expected, "cached rows must not undo the edit");
            assert!(model.busy, "the live confirmation is still pending");
            model.apply(
                Reply::Data {
                    rows: Rows::Items {
                        total: expected.len() as u32,
                        items: expected.clone(),
                        start: 0,
                    },
                    context_item: None,
                    cached: false,
                },
                &ProxyConfig::Off,
            );
            assert_eq!(rows(model), expected);
            assert!(!model.busy);
        }

        let mut removed = model();
        removed.demo("jellyfin-playlist");
        let source = removed.source.clone().unwrap();
        let original = rows(&removed);
        removed.edit(
            source.clone(),
            PlaylistEdit::Remove {
                id: "playlist1".into(),
                entries: vec!["entry1".into()],
            },
            &ProxyConfig::Off,
        );
        let optimistic = rows(&removed);
        assert_eq!(optimistic.len(), original.len() - 1);
        confirm(&mut removed, source, original, optimistic);

        let mut moved = model();
        moved.demo("jellyfin-playlist");
        let source = moved.source.clone().unwrap();
        let original = rows(&moved);
        moved.edit(
            source.clone(),
            PlaylistEdit::Move {
                id: "playlist1".into(),
                entry: "entry0".into(),
                index: 2,
            },
            &ProxyConfig::Off,
        );
        let optimistic = rows(&moved);
        assert_eq!(
            optimistic
                .iter()
                .map(|item| item.details.playlist_item_id.as_deref())
                .collect::<Vec<_>>(),
            [
                Some("entry1"),
                Some("entry2"),
                Some("entry0"),
                Some("entry3"),
                Some("entry4"),
                Some("entry5")
            ]
        );
        confirm(&mut moved, source, original, optimistic);
    }

    #[test]
    fn catalog_pages_are_independent_of_center_navigation_and_reject_stale_scope() {
        let mut model = model();
        let source = model.source.clone().unwrap();
        let album = model.catalog.items[0].clone();
        let (jobs, requests) = mpsc::channel();
        model.tx = Some(jobs);
        model.select_catalog(model.libraries[0].clone(), &ProxyConfig::Off);
        let first = requests.try_recv().unwrap();
        let request = first.catalog_request.unwrap();
        model.browse(
            View::Tracks {
                library_id: "music1".into(),
                library_name: "My music".into(),
                album_id: "album0".into(),
                name: "Fragments".into(),
            },
            0,
            &ProxyConfig::Off,
        );
        let center = model.view.clone();
        let old_generation = first.generation;
        let (events, replies) = mpsc::channel();
        model.rx = replies;
        events
            .send(Event {
                generation: old_generation,
                reply: Reply::Catalog {
                    request,
                    source: source.clone(),
                    rows: Rows::Items {
                        items: vec![album.clone()],
                        start: 0,
                        total: 2,
                    },
                    context_item: None,
                    cached: false,
                },
            })
            .unwrap();
        model.poll(&ProxyConfig::Off);
        assert_eq!(model.view, center);
        assert!(model.rows.is_none());
        assert_eq!(model.catalog.items, vec![album.clone()]);
        assert!(model.catalog.busy);
        let queued: Vec<_> = requests.try_iter().collect();
        assert!(queued.iter().any(|job| job.catalog_request == Some(request)
            && matches!(job.command, Command::Browse { start: 1, .. })));
        let mut second = album.clone();
        second.id = "album1".into();
        model.apply(
            Reply::Catalog {
                request,
                source: source.clone(),
                rows: Rows::Items {
                    items: vec![second],
                    start: 1,
                    total: 2,
                },
                context_item: None,
                cached: true,
            },
            &ProxyConfig::Off,
        );
        assert!(model.catalog.busy);
        model.apply(
            Reply::Catalog {
                request,
                source: source.clone(),
                rows: Rows::Items {
                    items: vec![album.clone()],
                    start: 1,
                    total: 2,
                },
                context_item: None,
                cached: false,
            },
            &ProxyConfig::Off,
        );
        assert!(!model.catalog.busy);
        assert_eq!(
            model.catalog.items.len(),
            2,
            "fresh page replaces its cached page"
        );
        let mut other_account = source.clone();
        other_account.user_id = "other".into();
        model.apply(
            Reply::Catalog {
                request,
                source: other_account,
                rows: Rows::Items {
                    items: vec![],
                    start: 0,
                    total: 0,
                },
                context_item: None,
                cached: false,
            },
            &ProxyConfig::Off,
        );
        assert_eq!(model.catalog.items.len(), 2);
        model.select_catalog(model.libraries[1].clone(), &ProxyConfig::Off);
        model.apply(
            Reply::Catalog {
                request,
                source,
                rows: Rows::Items {
                    items: vec![album],
                    start: 0,
                    total: 1,
                },
                context_item: None,
                cached: false,
            },
            &ProxyConfig::Off,
        );
        model.apply(
            Reply::CatalogError {
                request,
                error: "old account".into(),
            },
            &ProxyConfig::Off,
        );
        assert!(model.catalog.items.is_empty());
        assert!(model.catalog.error.is_none());
        assert!(model.catalog.busy);
    }

    #[test]
    fn switching_provider_preserves_jellyfin_navigation_and_catalog() {
        let mut model = model();
        let source = model.source.clone();
        let view = model.view.clone();
        model.select(Provider::Spotify, &ProxyConfig::Off);
        model.select(Provider::Jellyfin, &ProxyConfig::Off);
        assert_eq!(model.source, source);
        assert_eq!(model.view, view);
        assert!(matches!(model.rows, Some(Rows::Items { total: 6, .. })));
    }

    #[test]
    fn old_account_and_page_replies_cannot_replace_newer_navigation() {
        let mut model = model();
        let (events, rx) = mpsc::channel();
        model.rx = rx;
        let old = model.generation.load(Ordering::SeqCst);
        model.browse(View::Libraries, 0, &ProxyConfig::Off);
        events
            .send(Event {
                generation: old,
                reply: Reply::Connected(model.source.clone().unwrap()),
            })
            .unwrap();
        events
            .send(Event {
                generation: old,
                reply: Reply::Data {
                    rows: Rows::Items {
                        items: vec![],
                        start: 0,
                        total: 9000,
                    },
                    context_item: None,
                    cached: false,
                },
            })
            .unwrap();
        model.poll(&ProxyConfig::Off);
        assert_eq!(model.view, View::Libraries);
        assert!(model.rows.is_none());
    }

    #[test]
    fn failed_refresh_keeps_saved_rows_visible_and_stops_loading() {
        let mut model = model();
        model.browse(model.view.clone(), 0, &ProxyConfig::Off);
        model.apply(Reply::Error("Server unavailable".into()), &ProxyConfig::Off);
        assert!(!model.busy);
        assert!(matches!(model.rows, Some(Rows::Items { total: 6, .. })));
    }

    #[test]
    fn approval_polling_expires_and_late_approval_is_ignored_after_cancel() {
        let mut model = model();
        model.demo("jellyfin-approval");
        model.expires = Some(Instant::now() - Duration::from_secs(1));
        let old = model.generation.load(Ordering::SeqCst);
        model.poll(&ProxyConfig::Off);
        assert!(model.code.is_none());
        assert!(!model.busy);
        assert!(model.error.as_deref().unwrap().contains("expired"));
        assert_ne!(old, model.generation.load(Ordering::SeqCst));
    }

    #[test]
    fn restored_selection_does_not_undo_a_choice_already_made() {
        let mut model = model();
        model.select(Provider::Spotify, &ProxyConfig::Off);
        model.apply(
            Reply::Restored {
                source: None,
                servers: Vec::new(),
                provider: Provider::Jellyfin,
            },
            &ProxyConfig::Off,
        );
        assert_eq!(model.provider, Provider::Spotify);
    }

    #[test]
    fn successful_restore_clears_a_previous_error() {
        let mut model = model();
        model.error = Some("Saved sign-in is unavailable".into());
        model.apply(
            Reply::Restored {
                source: None,
                servers: Vec::new(),
                provider: Provider::Jellyfin,
            },
            &ProxyConfig::Off,
        );
        assert!(model.error.is_none());
    }

    #[test]
    fn restoring_saved_accounts_replays_a_combined_search_entered_at_startup() {
        let mut model = model();
        let source = model.source.take().unwrap();
        model.servers.clear();
        model.search_all("Miles Davis".into(), Some(Kind::Artist), &ProxyConfig::Off);

        model.apply(
            Reply::Restored {
                source: Some(source.clone()),
                servers: vec![source.clone()],
                provider: Provider::Spotify,
            },
            &ProxyConfig::Off,
        );

        assert_eq!(model.combined_search.term, "Miles Davis");
        assert_eq!(model.combined_search.kind, Some(Kind::Artist));
        assert!(matches!(
            model.combined_search.sources.as_slice(),
            [entry] if entry.source == source && entry.loading
        ));
    }

    #[test]
    fn combined_search_keeps_each_sources_result_and_discards_old_replies() {
        let mut model = model();
        let first = model.source.clone().unwrap();
        let mut second = first.clone();
        second.id = "fedcba9876543210fedcba9876543210".into();
        second.user_id = "upstairs-user".into();
        second.nickname = "Upstairs".into();
        model.servers.push(second.clone());
        model.search_all("Bonobo".into(), None, &ProxyConfig::Off);
        let request = model.combined_search.request;
        let song = serde_json::from_value(serde_json::json!({
            "Id": "track1",
            "Name": "Kerala"
        }))
        .unwrap();
        model.apply(
            Reply::CombinedSearch {
                request,
                source: first.clone(),
                result: Ok(vec![(
                    Kind::Song,
                    Page {
                        items: vec![song],
                        start_index: 0,
                        total_record_count: 1,
                    },
                )]),
            },
            &ProxyConfig::Off,
        );
        model.apply(
            Reply::CombinedSearch {
                request,
                source: second,
                result: Err("Upstairs is offline".into()),
            },
            &ProxyConfig::Off,
        );
        assert!(model.combined_search.sources[0].sections.is_some());
        assert_eq!(
            model.combined_search.sources[1].error.as_deref(),
            Some("Upstairs is offline")
        );

        model.apply(
            Reply::CombinedSearch {
                request: request.wrapping_sub(1),
                source: first,
                result: Err("stale".into()),
            },
            &ProxyConfig::Off,
        );
        assert!(model.combined_search.sources[0].error.is_none());
    }

    #[test]
    fn combined_home_keeps_each_sources_result_and_discards_old_replies() {
        let mut model = model();
        let first = model.source.clone().unwrap();
        let mut second = first.clone();
        second.id = "fedcba9876543210fedcba9876543210".into();
        second.user_id = "upstairs-user".into();
        second.nickname = "Upstairs".into();
        model.servers.push(second.clone());

        model.load_all_home(false, &ProxyConfig::Off);
        let request = model.combined_home.request;
        model.apply(
            Reply::CombinedHome {
                request,
                source: first.clone(),
                result: Ok(Rows::Home {
                    libraries: vec![],
                    recently_added: HomeShelf::default(),
                    recently_played: HomeShelf::default(),
                    frequently_played: HomeShelf::default(),
                }),
            },
            &ProxyConfig::Off,
        );
        model.apply(
            Reply::CombinedHome {
                request,
                source: second,
                result: Err("Upstairs is offline".into()),
            },
            &ProxyConfig::Off,
        );
        assert!(model.combined_home.sources[0].rows.is_some());
        assert_eq!(
            model.combined_home.sources[1].error.as_deref(),
            Some("Upstairs is offline")
        );

        model.apply(
            Reply::CombinedHome {
                request: request.wrapping_sub(1),
                source: first,
                result: Err("stale".into()),
            },
            &ProxyConfig::Off,
        );
        assert!(model.combined_home.sources[0].error.is_none());
    }

    #[test]
    fn combined_home_reuses_received_rows_until_forced() {
        let mut model = model();
        let source = model.source.clone().unwrap();
        model.load_all_home(false, &ProxyConfig::Off);
        let request = model.combined_home.request;
        model.apply(
            Reply::CombinedHome {
                request,
                source,
                result: Ok(Rows::Home {
                    libraries: vec![],
                    recently_added: HomeShelf::default(),
                    recently_played: HomeShelf::default(),
                    frequently_played: HomeShelf::default(),
                }),
            },
            &ProxyConfig::Off,
        );

        model.load_all_home(false, &ProxyConfig::Off);
        assert_eq!(model.combined_home.request, request);
        assert!(!model.combined_home.sources[0].loading);
        assert!(model.combined_home.sources[0].rows.is_some());

        model.load_all_home(true, &ProxyConfig::Off);
        assert_eq!(model.combined_home.request, request.wrapping_add(1));
        assert!(model.combined_home.sources[0].loading);
        assert!(model.combined_home.sources[0].rows.is_some());
    }

    #[test]
    fn combined_home_removing_pending_source_refans_remaining_sources() {
        let mut model = model();
        let first = model.source.clone().unwrap();
        let mut second = first.clone();
        second.id = "fedcba9876543210fedcba9876543210".into();
        second.user_id = "upstairs-user".into();
        second.nickname = "Upstairs".into();
        model.servers.push(second.clone());
        model.load_all_home(false, &ProxyConfig::Off);
        let old_request = model.combined_home.request;

        model.apply(
            Reply::ServersChanged {
                servers: vec![first.clone()],
                active: model.source.clone(),
            },
            &ProxyConfig::Off,
        );

        assert_eq!(model.combined_home.sources.len(), 1);
        assert!(model.combined_home.sources[0].source.same_identity(&first));
        assert!(model.combined_home.sources[0].loading);
        assert_eq!(model.combined_home.request, old_request.wrapping_add(1));
        let request = model.combined_home.request;
        model.apply(
            Reply::CombinedHome {
                request,
                source: first,
                result: Err("Still reachable, but failed this request".into()),
            },
            &ProxyConfig::Off,
        );
        assert!(!model.combined_home.sources[0].loading);
    }

    #[test]
    fn combined_library_publishes_pages_before_the_source_finishes() {
        let mut model = model();
        let first = model.source.clone().unwrap();
        let mut second = first.clone();
        second.id = "fedcba9876543210fedcba9876543210".into();
        second.user_id = "upstairs-user".into();
        second.nickname = "Upstairs".into();
        model.servers.push(second.clone());

        model.load_all_library(Kind::Album, false, &ProxyConfig::Off);
        let request = model.combined_library.request;
        let album: Item = serde_json::from_value(serde_json::json!({
            "Id": "album1",
            "Name": "Fragments"
        }))
        .unwrap();
        model.apply(
            Reply::CombinedLibrary {
                request,
                source: first.clone(),
                result: Ok(Page {
                    items: vec![album],
                    start_index: 0,
                    total_record_count: 2,
                }),
            },
            &ProxyConfig::Off,
        );
        assert!(model.combined_library.sources[0].loading);
        assert_eq!(
            model.combined_library.sources[0]
                .items
                .as_ref()
                .unwrap()
                .len(),
            1
        );
        let second_album: Item = serde_json::from_value(serde_json::json!({
            "Id": "album2",
            "Name": "Migration"
        }))
        .unwrap();
        model.apply(
            Reply::CombinedLibrary {
                request,
                source: first.clone(),
                result: Ok(Page {
                    items: vec![second_album],
                    start_index: 1,
                    total_record_count: 2,
                }),
            },
            &ProxyConfig::Off,
        );
        assert!(!model.combined_library.sources[0].loading);
        assert_eq!(
            model.combined_library.sources[0]
                .items
                .as_ref()
                .unwrap()
                .len(),
            2
        );
        model.apply(
            Reply::CombinedLibrary {
                request,
                source: second,
                result: Err("Upstairs is offline".into()),
            },
            &ProxyConfig::Off,
        );

        assert_eq!(
            model.combined_library.sources[1].error.as_deref(),
            Some("Upstairs is offline")
        );

        model.apply(
            Reply::CombinedLibrary {
                request: request.wrapping_sub(1),
                source: first,
                result: Err("stale".into()),
            },
            &ProxyConfig::Off,
        );
        assert!(model.combined_library.sources[0].error.is_none());
    }

    #[test]
    fn combined_library_reuses_rows_until_forced_or_the_shelf_changes() {
        let mut model = model();
        let source = model.source.clone().unwrap();
        model.load_all_library(Kind::Album, false, &ProxyConfig::Off);
        let request = model.combined_library.request;
        model.apply(
            Reply::CombinedLibrary {
                request,
                source,
                result: Ok(Page {
                    items: Vec::new(),
                    start_index: 0,
                    total_record_count: 0,
                }),
            },
            &ProxyConfig::Off,
        );

        model.load_all_library(Kind::Album, false, &ProxyConfig::Off);
        assert_eq!(model.combined_library.request, request);
        assert!(!model.combined_library.sources[0].loading);

        model.load_all_library(Kind::Album, true, &ProxyConfig::Off);
        assert_eq!(model.combined_library.request, request.wrapping_add(1));
        assert!(model.combined_library.sources[0].loading);
        assert!(model.combined_library.sources[0].items.is_some());

        model.load_all_library(Kind::Artist, false, &ProxyConfig::Off);
        assert_eq!(model.combined_library.kind, Kind::Artist);
        assert!(model.combined_library.sources[0].items.is_none());
    }

    #[test]
    fn combined_library_refans_when_saved_sources_change() {
        let mut model = model();
        let first = model.source.clone().unwrap();
        let mut second = first.clone();
        second.id = "fedcba9876543210fedcba9876543210".into();
        second.user_id = "upstairs-user".into();
        second.nickname = "Upstairs".into();
        model.servers.push(second);
        model.load_all_library(Kind::Playlist, false, &ProxyConfig::Off);
        let old_request = model.combined_library.request;

        model.apply(
            Reply::ServersChanged {
                servers: vec![first.clone()],
                active: model.source.clone(),
            },
            &ProxyConfig::Off,
        );

        assert_eq!(model.combined_library.sources.len(), 1);
        assert!(
            model.combined_library.sources[0]
                .source
                .same_identity(&first)
        );
        assert!(model.combined_library.sources[0].loading);
        assert_eq!(model.combined_library.request, old_request.wrapping_add(1));
    }

    #[test]
    fn empty_combined_search_clears_results_without_loading_sources() {
        let mut model = model();
        model.search_all("Bonobo".into(), None, &ProxyConfig::Off);
        let request = model.combined_search.request;
        assert!(!model.combined_search.sources.is_empty());

        model.search_all("   ".into(), Some(Kind::Song), &ProxyConfig::Off);

        assert_eq!(model.combined_search.request, request.wrapping_add(1));
        assert_eq!(model.combined_search.term, "   ");
        assert!(model.combined_search.kind.is_none());
        assert!(model.combined_search.sources.is_empty());
    }

    #[test]
    fn combined_result_navigation_prepares_the_exact_saved_source() {
        let mut model = model();
        let mut upstairs = model.source.clone().unwrap();
        upstairs.id = "fedcba9876543210fedcba9876543210".into();
        upstairs.user_id = "upstairs-user".into();
        upstairs.nickname = "Upstairs".into();
        model.servers.push(upstairs.clone());
        let view = View::Tracks {
            library_id: String::new(),
            library_name: String::new(),
            album_id: "album-upstairs".into(),
            name: "Upstairs album".into(),
        };

        model.open_source_view(upstairs.clone(), view.clone(), &ProxyConfig::Off);
        assert_ne!(model.source.as_ref(), Some(&upstairs));
        model.apply(Reply::Activated(upstairs.clone()), &ProxyConfig::Off);

        assert_eq!(model.source, Some(upstairs));
        assert_eq!(model.view, view);
    }

    #[test]
    fn failed_sign_out_can_be_retried_without_losing_source_identity() {
        let mut model = model();
        let source = model.source.clone();
        model.sign_out(&ProxyConfig::Off);
        model.apply(
            Reply::Error("Could not revoke saved sign-in".into()),
            &ProxyConfig::Off,
        );
        assert_eq!(model.source, source);
        model.apply(Reply::SignedOut, &ProxyConfig::Off);
        assert!(model.source.is_none());
        assert!(model.rows.is_none());
    }
}
