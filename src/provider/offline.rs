//! The local catalog reuses provider identities and the shared Library.
use std::collections::{HashMap, HashSet};

use super::{ItemReference, LibraryAction, LibraryData, LibraryItem, MediaKind, ProviderStamp};
use crate::{
    app::App,
    jellyfin::{Item, artwork, browser::Source},
    model::{Action, Dialog, Page},
    settings::{LibraryShelf, LibrarySort},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OfflinePage {
    Home,
    Search,
    Collection {
        reference: ItemReference,
        kind: MediaKind,
    },
    Settings,
}

#[derive(Clone, Debug)]
pub enum OfflineAction {
    Select,
    Open(OfflinePage),
    Play {
        page: OfflinePage,
        track: ItemReference,
        index: usize,
    },
}

pub(crate) struct OfflineLibrary {
    history: Vec<OfflinePage>,
    index: usize,
    pub query: String,
    shelf: LibraryShelf,
    filter: String,
    sort: LibrarySort,
}

impl Default for OfflineLibrary {
    fn default() -> Self {
        Self {
            history: vec![OfflinePage::Home],
            index: 0,
            query: String::new(),
            shelf: LibraryShelf::Albums,
            filter: String::new(),
            sort: LibrarySort::Library,
        }
    }
}

impl OfflineLibrary {
    pub fn page(&self) -> &OfflinePage {
        &self.history[self.index]
    }

    fn open(&mut self, page: OfflinePage) {
        if self.page() != &page {
            self.history.truncate(self.index + 1);
            self.history.push(page);
            self.index += 1;
        }
    }

    pub fn can_back(&self) -> bool {
        self.index > 0
    }

    pub fn can_forward(&self) -> bool {
        self.index + 1 < self.history.len()
    }

    fn kind(&self) -> MediaKind {
        match self.shelf {
            LibraryShelf::Artists => MediaKind::Artist,
            LibraryShelf::Playlists => MediaKind::Playlist,
            _ => MediaKind::Album,
        }
    }
}

/// An adapter supplies catalog metadata and track order. Library rows and
/// actions use the same provider references as their online counterparts.
struct Collection<'a> {
    id: &'a str,
    name: &'a str,
    track: &'a Item,
}

struct JellyfinDownloads<'a> {
    source: &'a Source,
    items: &'a [Item],
    collections: &'a [crate::jellyfin::downloads::Collection],
}

impl<'a> JellyfinDownloads<'a> {
    fn reference(&self, item: &str) -> ItemReference {
        ItemReference::Jellyfin {
            source: self.source.id.clone(),
            account: self.source.user_id.clone(),
            item: item.to_owned(),
        }
    }

    fn collections(&self, kind: MediaKind) -> Vec<Collection<'a>> {
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        if kind == MediaKind::Artist {
            for track in self.items {
                for artist in &track.artist_items {
                    if let Some(name) = artist.name.as_deref()
                        && seen.insert(artist.id.as_str())
                    {
                        entries.push(Collection {
                            id: &artist.id,
                            name,
                            track,
                        });
                    }
                }
            }
            return entries;
        }
        let Some(prefix) = collection_prefix(kind) else {
            return entries;
        };
        let by_id: HashMap<&str, &Item> = self
            .items
            .iter()
            .map(|item| (item.id.as_str(), item))
            .collect();
        for record in self.collections {
            if let Some(id) = record.key.strip_prefix(prefix)
                && let Some(track) = record.items.iter().find_map(|id| by_id.get(id.as_str()))
                && seen.insert(id)
            {
                entries.push(Collection {
                    id,
                    name: &record.name,
                    track,
                });
            }
        }
        if kind == MediaKind::Album {
            for track in self.items {
                if let (Some(id), Some(name)) = (track.album_id.as_deref(), track.album.as_deref())
                    && seen.insert(id)
                {
                    entries.push(Collection { id, name, track });
                }
            }
        }
        entries
    }

    fn collection_tracks(&self, reference: &ItemReference, kind: MediaKind) -> Vec<Item> {
        let ItemReference::Jellyfin { item: id, .. } = reference else {
            return Vec::new();
        };
        if reference.stamp() != ProviderStamp::jellyfin(self.source) {
            return Vec::new();
        }
        let mut tracks = Vec::new();
        if let Some(prefix) = collection_prefix(kind)
            && let Some(record) = self
                .collections
                .iter()
                .find(|record| record.key == format!("{prefix}{id}"))
        {
            let by_id: HashMap<&str, &Item> = self
                .items
                .iter()
                .map(|item| (item.id.as_str(), item))
                .collect();
            tracks.extend(
                record
                    .items
                    .iter()
                    .filter_map(|id| by_id.get(id.as_str()).copied())
                    .cloned(),
            );
        }
        match kind {
            MediaKind::Album => {
                let seen: HashSet<String> = tracks.iter().map(|track| track.id.clone()).collect();
                tracks.extend(
                    self.items
                        .iter()
                        .filter(|track| {
                            track.album_id.as_ref() == Some(id) && !seen.contains(&track.id)
                        })
                        .cloned(),
                );
                tracks.sort_by_key(|track| (track.parent_index_number, track.index_number));
            }
            MediaKind::Artist => tracks.extend(
                self.items
                    .iter()
                    .filter(|track| track.artist_items.iter().any(|artist| &artist.id == id))
                    .cloned(),
            ),
            _ => {}
        }
        tracks
    }
}

fn collection_prefix(kind: MediaKind) -> Option<&'static str> {
    match kind {
        MediaKind::Album => Some("album:"),
        MediaKind::Playlist => Some("playlist:"),
        _ => None,
    }
}

impl App {
    fn offline_catalog(&self) -> Option<JellyfinDownloads<'_>> {
        let source = self.jellyfin.source.as_ref()?;
        Some(JellyfinDownloads {
            source,
            items: &self.jellyfin.downloaded_items,
            collections: &self.jellyfin.downloaded_collections,
        })
    }

    pub(crate) fn offline_library_data(&self) -> LibraryData {
        let library = &self.offline_library;
        LibraryData {
            items: self.offline_cards(library.kind(), ""),
            recent_ranks: HashMap::new(),
            load_more: None,
            collections: Vec::new(),
            collection: None,
            filter: library.filter.clone(),
            sort: library.sort,
            loading: self.jellyfin.download_index_loading(),
            error: None,
            home: Action::Open(Page::Home),
            home_selected: *library.page() == OfflinePage::Home,
            shelf: library.shelf,
            shelves: vec![
                LibraryShelf::Albums,
                LibraryShelf::Artists,
                LibraryShelf::Playlists,
            ],
            sorts: vec![LibrarySort::Library, LibrarySort::Name],
            sources: Vec::new(),
            source: None,
            source_order: false,
        }
    }

    pub(crate) fn offline_home_cards(&self) -> Vec<LibraryItem> {
        self.offline_cards(self.offline_library.kind(), "")
    }

    pub(crate) fn offline_cards(&self, kind: MediaKind, query: &str) -> Vec<LibraryItem> {
        let Some(catalog) = self.offline_catalog() else {
            return Vec::new();
        };
        let query = query.trim().to_lowercase();
        catalog
            .collections(kind)
            .into_iter()
            .filter(|entry| {
                entry.name.to_lowercase().contains(&query)
                    || (kind == MediaKind::Album
                        && entry
                            .track
                            .artists
                            .iter()
                            .any(|artist| artist.to_lowercase().contains(&query)))
            })
            .map(|entry| {
                let reference = catalog.reference(entry.id);
                let page = OfflinePage::Collection {
                    reference: reference.clone(),
                    kind,
                };
                LibraryItem {
                    reference,
                    name: entry.name.to_owned(),
                    subtitle: if kind == MediaKind::Album {
                        entry.track.artists.join(", ")
                    } else {
                        String::new()
                    },
                    artwork: (kind == MediaKind::Album)
                        .then(|| artwork::Reference::for_item(catalog.source, entry.track))
                        .flatten()
                        .map(|art| format!("cached:{}", art.uri())),
                    open: Action::Offline(OfflineAction::Open(page.clone())),
                    play: None,
                    kind,
                    menu: Vec::new(),
                    round: kind == MediaKind::Artist,
                    selected: self.offline_library.page() == &page,
                    current: false,
                }
            })
            .collect()
    }

    pub(crate) fn offline_tracks(&self, page: &OfflinePage) -> Vec<Item> {
        let Some(catalog) = self.offline_catalog() else {
            return Vec::new();
        };
        match page {
            OfflinePage::Collection { reference, kind } => {
                catalog.collection_tracks(reference, *kind)
            }
            OfflinePage::Search => {
                let query = self.offline_library.query.trim().to_lowercase();
                if query.is_empty() {
                    return Vec::new();
                }
                catalog
                    .items
                    .iter()
                    .filter(|item| {
                        item.name
                            .as_deref()
                            .unwrap_or_default()
                            .to_lowercase()
                            .contains(&query)
                            || item
                                .album
                                .as_deref()
                                .unwrap_or_default()
                                .to_lowercase()
                                .contains(&query)
                            || item
                                .artists
                                .iter()
                                .any(|artist| artist.to_lowercase().contains(&query))
                    })
                    .cloned()
                    .collect()
            }
            OfflinePage::Home => catalog.items.to_vec(),
            OfflinePage::Settings => Vec::new(),
        }
    }

    pub(crate) fn offline_collection_item(
        &self,
        reference: &ItemReference,
        kind: MediaKind,
    ) -> Option<LibraryItem> {
        self.offline_cards(kind, "")
            .into_iter()
            .find(|entry| &entry.reference == reference)
    }

    pub(crate) fn remove_offline_album(
        &self,
        reference: &ItemReference,
        tracks: &[Item],
    ) -> Option<Action> {
        let catalog = self.offline_catalog()?;
        let ItemReference::Jellyfin { item, .. } = reference else {
            return None;
        };
        if reference.stamp() != ProviderStamp::jellyfin(catalog.source)
            || tracks.is_empty()
            || self.jellyfin.download_pending
        {
            return None;
        }
        Some(Action::Jellyfin(
            crate::jellyfin::browser::BrowserAction::Download {
                source: catalog.source.clone(),
                operation: crate::jellyfin::downloads::Operation::RemoveAlbum {
                    id: item.clone(),
                    visible_tracks: tracks.iter().map(|track| track.id.clone()).collect(),
                },
            },
        ))
    }

    pub(crate) fn offline_download_controls(&self) -> Option<Action> {
        (!self.jellyfin.download_pending && !self.jellyfin.downloaded_items.is_empty())
            .then(|| self.jellyfin.source.clone())
            .flatten()
            .map(|source| Action::ShowDialog(Dialog::ConfirmRemoveJellyfinDownloads(source)))
    }

    pub(crate) fn apply_offline_library(&mut self, action: LibraryAction) {
        match action {
            LibraryAction::Shelf(shelf) if shelf != LibraryShelf::Podcasts => {
                self.offline_library.shelf = shelf;
                self.offline_library.open(OfflinePage::Home);
            }
            LibraryAction::Filter(filter) => self.offline_library.filter = filter,
            LibraryAction::Sort(sort) => self.offline_library.sort = sort,
            LibraryAction::Refresh => self
                .jellyfin
                .refresh_download_index(&self.applied_jellyfin_proxy()),
            _ => {}
        }
    }

    pub(crate) fn apply_offline_navigation(&mut self, action: &Action) -> bool {
        let page = match action {
            Action::Open(Page::Home) => OfflinePage::Home,
            Action::Open(Page::Settings) => OfflinePage::Settings,
            Action::Open(Page::Search) | Action::FocusSearch => {
                if matches!(action, Action::FocusSearch) {
                    self.search.focus_requested = true;
                }
                OfflinePage::Search
            }
            Action::Search(query) => {
                self.offline_library.query = query.clone();
                OfflinePage::Search
            }
            Action::Back => {
                if self.offline_library.can_back() {
                    self.offline_library.index -= 1;
                }
                return true;
            }
            Action::Forward => {
                if self.offline_library.can_forward() {
                    self.offline_library.index += 1;
                }
                return true;
            }
            Action::OpenProviderArtist { artist, .. } => {
                if self
                    .offline_collection_item(artist, MediaKind::Artist)
                    .is_none()
                {
                    return true;
                }
                OfflinePage::Collection {
                    reference: artist.clone(),
                    kind: MediaKind::Artist,
                }
            }
            _ => return false,
        };
        self.offline_library.open(page);
        true
    }

    pub(crate) fn apply_offline_action(&mut self, action: OfflineAction) {
        if matches!(action, OfflineAction::Select) {
            self.catalog_return = None;
            self.catalog_forward = None;
            self.set_catalog_scope(super::CatalogScope::Offline);
            return;
        }
        if self.catalog_scope() != super::CatalogScope::Offline {
            return;
        }
        match action {
            OfflineAction::Open(page) => self.offline_library.open(page),
            OfflineAction::Play { page, track, index } => {
                if self.offline_library.page() != &page {
                    return;
                }
                let Some(catalog) = self.offline_catalog() else {
                    return;
                };
                let tracks = self.offline_tracks(&page);
                let Some(item) = tracks
                    .get(index)
                    .filter(|item| catalog.reference(&item.id) == track)
                    .cloned()
                else {
                    return;
                };
                let source = catalog.source.clone();
                let context = match page {
                    OfflinePage::Collection {
                        reference: ItemReference::Jellyfin { item, .. },
                        ..
                    } => item,
                    _ => "downloads".into(),
                };
                self.play_offline_jellyfin(source, context, item, tracks, index);
            }
            OfflineAction::Select => {}
        }
    }
}
