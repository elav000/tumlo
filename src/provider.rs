//! Provider identities and presentation data for shared views.
//! Browsing selection remains independent of playback ownership and catalogs.
use serde::{Deserialize, Serialize};

pub mod offline;
pub mod stream;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Provider {
    Spotify,
    #[default]
    Jellyfin,
}

/// Which catalogs the browsing surface composes. This is deliberately
/// separate from `Provider`: a combined catalog owns no playback engine,
/// device controls or queue lifecycle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CatalogScope {
    #[default]
    Separate,
    All,
    Offline,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CatalogPage {
    #[default]
    Home,
    Search,
}

/// One configured catalog occurrence. Provider stamps retain the exact
/// source/account identity needed by navigation without exposing credentials
/// or transport URLs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogSource {
    pub stamp: ProviderStamp,
    pub provider: Provider,
    pub label: String,
}

/// A provider-native page reached from a composed catalog. The destination
/// retains the exact source identity needed to enter and later revisit it;
/// the app shell only records the reversible navigation edge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CatalogDestination {
    Spotify(crate::model::Page),
    Jellyfin {
        source: Box<crate::jellyfin::browser::Source>,
        view: crate::jellyfin::browser::View,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CatalogEdge {
    pub origin: CatalogPage,
    pub destination: CatalogDestination,
}

impl Provider {
    /// Spotify connection and playback state belongs only to Spotify's view.
    pub fn uses_spotify_connection(self) -> bool {
        matches!(self, Self::Spotify)
    }

    /// Soloist is a Spotify playback engine, not a shared player capability.
    pub fn supports_soloist(self) -> bool {
        self.uses_spotify_connection()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MediaKind {
    #[default]
    Album,
    Artist,
    Playlist,
    Song,
}

/// The device control the shared player bar can render for the active
/// playback provider. Spotify owns Connect routing; Jellyfin uses the host's
/// local audio output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerDeviceControl {
    SpotifyConnect,
    AudioOutput,
}

/// The active provider's central-page route. Shared pages keep one renderer;
/// provider catalogs supply their own presentation through `Collection`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CentralPage {
    Spotify(crate::model::Page),
    Search(Provider),
    CombinedHome,
    CombinedSearch,
    Offline,
    Settings,
    Collection,
}

/// Provider-owned shell data consumed by the central page without inspecting
/// service-specific browser state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CentralPagePresentation {
    pub route: CentralPage,
    pub key: String,
    pub overview: bool,
    pub tint_artwork: Option<String>,
}

/// The global search field is shared, while each provider owns its query and
/// page state until combined catalogs exist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlobalSearchPresentation {
    pub provider: Provider,
    pub scope: CatalogScope,
    pub query: String,
    pub page_active: bool,
}

/// Provider-owned destinations rendered by the shared now-playing bar.
/// Actions retain the source identity needed to reject stale account links.
pub struct PlaybackContextNavigation {
    pub item: Option<crate::model::Action>,
    pub artists: Vec<Option<crate::model::Action>>,
}

/// Provider-owned state consumed by the shared playlist dialogs.
pub struct PlaylistDialogPresentation {
    pub busy: bool,
    pub error: Option<String>,
    pub delete_body: Option<String>,
}

pub enum DetailLoadMode {
    Scroll,
    Button,
}

pub struct DetailPagination {
    pub mode: DetailLoadMode,
    pub next: Option<crate::model::Action>,
    pub retry: bool,
}

pub fn spotify_artist_pagination(id: &str) -> DetailPagination {
    DetailPagination {
        mode: DetailLoadMode::Button,
        next: Some(crate::model::Action::LoadMoreArtistAlbums(id.to_owned())),
        retry: false,
    }
}

/// Provider identities stay explicit even when the same view draws both catalogs.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ItemReference {
    Spotify {
        uri: String,
    },
    Jellyfin {
        source: String,
        account: String,
        item: String,
    },
}

impl ItemReference {
    pub fn spotify_artist(id: &str) -> Self {
        Self::Spotify {
            uri: format!("spotify:artist:{id}"),
        }
    }

    pub fn provider(&self) -> Provider {
        match self {
            Self::Spotify { .. } => Provider::Spotify,
            Self::Jellyfin { .. } => Provider::Jellyfin,
        }
    }
    pub fn stamp(&self) -> ProviderStamp {
        match self {
            Self::Spotify { .. } => ProviderStamp::Spotify,
            Self::Jellyfin {
                source, account, ..
            } => ProviderStamp::Jellyfin {
                source: source.clone(),
                account: account.clone(),
            },
        }
    }
    pub fn uri(&self) -> String {
        match self {
            Self::Spotify { uri } => uri.clone(),
            Self::Jellyfin { source, item, .. } => format!("jellyfin:{source}:{item}"),
        }
    }
}

pub fn artist_navigation_action(
    reference: ItemReference,
    name: impl Into<String>,
    library: Option<String>,
) -> crate::model::Action {
    crate::model::Action::OpenProviderArtist {
        artist: reference,
        name: name.into(),
        library,
    }
}

pub fn spotify_artist_action(id: &str, name: impl Into<String>) -> crate::model::Action {
    artist_navigation_action(ItemReference::spotify_artist(id), name, None)
}

/// Service-neutral metadata consumed by the existing track-row renderer.
pub struct TrackPresentation {
    pub reference: ItemReference,
    pub title: String,
    pub artists: Vec<String>,
    pub album: String,
    pub artwork: Option<String>,
    pub duration_ms: u64,
    pub number: Option<u32>,
    pub disc_number: Option<u32>,
}

/// Providers do not always report the first disc explicitly. Treat a missing
/// or zero value as disc one so a partly populated album still groups cleanly.
pub(crate) fn album_disc(number: Option<u32>) -> u32 {
    number.unwrap_or(1).max(1)
}

pub(crate) fn has_multiple_discs(numbers: impl IntoIterator<Item = Option<u32>>) -> bool {
    let mut discs = numbers.into_iter().map(album_disc);
    let Some(first) = discs.next() else {
        return false;
    };
    discs.any(|disc| disc != first)
}

/// Data and capabilities consumed by the existing Library controls and rows.
/// A future Combined provider can compose these entries while retaining identity.
pub struct LibraryItem {
    pub reference: ItemReference,
    pub name: String,
    pub subtitle: String,
    pub artwork: Option<String>,
    pub open: crate::model::Action,
    pub play: Option<crate::model::Action>,
    pub kind: MediaKind,
    pub menu: Vec<(String, crate::model::Action)>,
    pub round: bool,
    pub selected: bool,
    pub current: bool,
}

pub struct LibraryData {
    pub items: Vec<LibraryItem>,
    /// Provider-owned newest-first ranks for the selected shelf. Shared UI
    /// sorts these opaque identities without knowing how each catalog records
    /// playback history.
    pub recent_ranks: std::collections::HashMap<ItemReference, usize>,
    /// Provider-owned continuation for the shared sidebar's current shelf.
    pub load_more: Option<crate::model::Action>,
    pub collections: Vec<(String, String)>,
    pub collection: Option<String>,
    pub filter: String,
    pub sort: crate::settings::LibrarySort,
    pub loading: bool,
    pub error: Option<String>,
    pub home: crate::model::Action,
    pub home_selected: bool,
    pub shelf: crate::settings::LibraryShelf,
    pub shelves: Vec<crate::settings::LibraryShelf>,
    pub sorts: Vec<crate::settings::LibrarySort>,
    /// Sources available to a composed Library. Empty for native provider views.
    pub sources: Vec<CatalogSource>,
    /// The effective composed-Library source filter. `None` means all sources.
    pub source: Option<ProviderStamp>,
    /// The stable ordering mode groups a composed Library by source.
    pub source_order: bool,
}

const COMBINED_LIBRARY_SORTS: [crate::settings::LibrarySort; 3] = [
    crate::settings::LibrarySort::Library,
    crate::settings::LibrarySort::RecentlyPlayed,
    crate::settings::LibrarySort::Name,
];

#[derive(Clone, Debug)]
pub enum LibraryAction {
    Filter(String),
    Shelf(crate::settings::LibraryShelf),
    Sort(crate::settings::LibrarySort),
    Source(Option<ProviderStamp>),
    Collection(String),
    Refresh,
}

impl ItemReference {
    /// Account-scoped context keys also feed the existing recent-context order.
    pub fn context_key(&self) -> String {
        self.context_key_for(MediaKind::Album)
    }
    pub fn context_key_for(&self, kind: MediaKind) -> String {
        let kind = match kind {
            MediaKind::Album => "album",
            MediaKind::Artist => "artist",
            MediaKind::Playlist => "playlist",
            MediaKind::Song => "song",
        };
        match self {
            Self::Spotify { uri } => uri.clone(),
            Self::Jellyfin {
                source,
                account,
                item,
            } => format!("provider:jellyfin:{source}:{account}:{kind}:{item}"),
        }
    }
}

impl crate::app::App {
    pub fn playlist_dialog_presentation(
        &self,
        dialog: &crate::model::Dialog,
    ) -> PlaylistDialogPresentation {
        use crate::{i18n::gettext, model::Dialog};

        let provider_source = self.jellyfin.dialog_source.as_ref();
        let delete_body = match dialog {
            Dialog::ConfirmDeletePlaylist { name, .. } if provider_source.is_some() => Some(
                gettext(
                    self.locale,
                    "Delete “{name}”? This removes the playlist from your Jellyfin server.",
                )
                .replace("{name}", name),
            ),
            Dialog::ConfirmDeletePlaylist {
                name, owned: true, ..
            } => Some(
                gettext(
                    self.locale,
                    "Delete “{name}”? You can recover it from Spotify for 90 days.",
                )
                .replace("{name}", name),
            ),
            Dialog::ConfirmDeletePlaylist {
                name, owned: false, ..
            } => Some(
                gettext(
                    self.locale,
                    "“{name}” will no longer appear in Your Library.",
                )
                .replace("{name}", name),
            ),
            _ => None,
        };
        PlaylistDialogPresentation {
            busy: if provider_source.is_some() {
                self.jellyfin.edit_busy
            } else {
                self.playlist_busy
            },
            error: provider_source.and(self.jellyfin.edit_error.clone()),
            delete_body,
        }
    }

    pub fn playback_context_navigation(
        &self,
        now: &crate::app::NowPlaying,
    ) -> PlaybackContextNavigation {
        use crate::{
            jellyfin::browser::{BrowserAction, View},
            model::{Action, Page},
        };

        match &now.stamp {
            ProviderStamp::Spotify => PlaybackContextNavigation {
                item: now
                    .album_id
                    .as_ref()
                    .map(|id| Action::Open(Page::Album(id.clone())))
                    .or_else(|| {
                        now.show_id
                            .as_ref()
                            .map(|id| Action::Open(Page::Show(id.clone())))
                    }),
                artists: now
                    .artists
                    .iter()
                    .map(|artist| {
                        artist
                            .id
                            .as_deref()
                            .map(|id| spotify_artist_action(id, artist.name.clone()))
                    })
                    .collect(),
            },
            ProviderStamp::Jellyfin {
                source: source_id,
                account,
            } => {
                let Some((source, _)) = self.jellyfin_player.context() else {
                    return PlaybackContextNavigation {
                        item: None,
                        artists: vec![None; now.artists.len()],
                    };
                };
                if &source.id != source_id || &source.user_id != account {
                    return PlaybackContextNavigation {
                        item: None,
                        artists: vec![None; now.artists.len()],
                    };
                }
                let item = now.album_id.as_ref().map(|album_id| {
                    Action::Jellyfin(BrowserAction::OpenQueueContext {
                        source: source.clone(),
                        view: View::Tracks {
                            library_id: String::new(),
                            library_name: String::new(),
                            album_id: album_id.clone(),
                            name: now.album_name.clone(),
                        },
                    })
                });
                let artists = now
                    .artists
                    .iter()
                    .map(|artist| {
                        artist.id.as_ref().map(|id| {
                            artist_navigation_action(
                                ItemReference::Jellyfin {
                                    source: source_id.clone(),
                                    account: account.clone(),
                                    item: id.clone(),
                                },
                                artist.name.clone(),
                                None,
                            )
                        })
                    })
                    .collect();
                PlaybackContextNavigation { item, artists }
            }
        }
    }

    pub fn central_page_presentation(&self) -> CentralPagePresentation {
        use crate::jellyfin::browser::View;
        use crate::model::Page;

        if self.catalog_scope() == CatalogScope::Offline {
            let page = self.offline_library.page();
            return CentralPagePresentation {
                route: if *page == offline::OfflinePage::Settings {
                    CentralPage::Settings
                } else {
                    CentralPage::Offline
                },
                key: format!("offline:{page:?}"),
                overview: !matches!(page, offline::OfflinePage::Collection { .. }),
                tint_artwork: None,
            };
        }

        if self.shows_combined_catalog() {
            let (route, key) = match self.catalog_page {
                CatalogPage::Home => (CentralPage::CombinedHome, "combined:home"),
                CatalogPage::Search => (CentralPage::CombinedSearch, "combined:search"),
            };
            return CentralPagePresentation {
                route,
                key: key.into(),
                overview: true,
                tint_artwork: None,
            };
        }

        if self.selected_provider() == Provider::Jellyfin {
            let route = match self.jellyfin.view {
                View::Settings => CentralPage::Settings,
                View::Search { .. } => CentralPage::Search(Provider::Jellyfin),
                _ => CentralPage::Collection,
            };
            let tint_artwork = self.jellyfin.album.as_ref().and_then(|item| {
                self.jellyfin
                    .source
                    .as_ref()
                    .and_then(|source| crate::jellyfin::artwork::Reference::for_item(source, item))
                    .map(|art| art.uri())
            });
            return CentralPagePresentation {
                route,
                key: format!(
                    "jellyfin:{:?}:{:?}",
                    self.jellyfin.source, self.jellyfin.view
                ),
                overview: self.jellyfin.view.context_id().is_none(),
                tint_artwork,
            };
        }

        let page = self.page().clone();
        let route = match page {
            Page::Search => CentralPage::Search(Provider::Spotify),
            Page::Settings => CentralPage::Settings,
            _ => CentralPage::Spotify(page.clone()),
        };
        CentralPagePresentation {
            route,
            key: page.encode(),
            overview: matches!(
                page,
                Page::Home | Page::Search | Page::Settings | Page::Queue
            ),
            tint_artwork: None,
        }
    }

    pub fn global_search_presentation(&self) -> GlobalSearchPresentation {
        if self.catalog_scope() == CatalogScope::Offline {
            return GlobalSearchPresentation {
                provider: self.selected_provider(),
                scope: CatalogScope::Offline,
                query: self.offline_library.query.clone(),
                page_active: *self.offline_library.page() == offline::OfflinePage::Search,
            };
        }
        if self.catalog_scope() == CatalogScope::All {
            return GlobalSearchPresentation {
                provider: self.selected_provider(),
                scope: CatalogScope::All,
                query: self.search.query.clone(),
                page_active: self.catalog_return.is_none()
                    && self.catalog_page == CatalogPage::Search,
            };
        }
        match self.selected_provider() {
            Provider::Spotify => GlobalSearchPresentation {
                provider: Provider::Spotify,
                scope: self.catalog_scope(),
                query: self.search.query.clone(),
                page_active: matches!(self.page(), crate::model::Page::Search),
            },
            Provider::Jellyfin => GlobalSearchPresentation {
                provider: Provider::Jellyfin,
                scope: self.catalog_scope(),
                query: self.jellyfin.search_input.clone(),
                page_active: matches!(
                    self.jellyfin.view,
                    crate::jellyfin::browser::View::Search { .. }
                ),
            },
        }
    }

    pub fn set_global_search_query(&mut self, query: String) {
        if self.catalog_scope() == CatalogScope::Offline {
            self.offline_library.query = query;
            return;
        }
        if self.catalog_scope() == CatalogScope::All {
            self.search.query = query.clone();
            self.jellyfin.search_input = query;
            return;
        }
        match self.selected_provider() {
            Provider::Spotify => self.search.query = query,
            Provider::Jellyfin => self.jellyfin.search_input = query,
        }
    }

    pub fn mark_global_search_typed(&mut self) {
        if self.catalog_scope() == CatalogScope::Offline {
            self.apply_offline_navigation(&crate::model::Action::Open(crate::model::Page::Search));
            return;
        }
        let now = std::time::Instant::now();
        if self.catalog_scope() == CatalogScope::All {
            self.search.typed_at = Some(now);
            self.jellyfin.search_typed_at = None;
            return;
        }
        match self.selected_provider() {
            Provider::Spotify => self.search.typed_at = Some(now),
            Provider::Jellyfin => self.jellyfin.search_typed_at = Some(now),
        }
    }

    /// Pagination capability for the selected provider's appendable page.
    pub fn provider_page_pagination(&self) -> Option<DetailPagination> {
        use crate::jellyfin::browser::{BrowserAction, Rows, View};
        let view = &self.jellyfin.view;
        if !self.jellyfin_selected() || !view.appends_pages() {
            return None;
        }
        let source = self.jellyfin.source.as_ref()?;
        let mode = if view.is_tracks()
            || (matches!(view, View::Albums { .. }) && self.jellyfin.filter.trim().is_empty())
        {
            DetailLoadMode::Scroll
        } else {
            DetailLoadMode::Button
        };
        let next = match &self.jellyfin.rows {
            Some(Rows::Items {
                items,
                start: 0,
                total,
            }) if !self.jellyfin.busy && !items.is_empty() && (items.len() as u32) < *total => {
                Some(crate::model::Action::Jellyfin(
                    BrowserAction::LoadMorePage {
                        source: source.clone(),
                        view: view.clone(),
                        expected: items.len() as u32,
                    },
                ))
            }
            _ => None,
        };
        Some(DetailPagination {
            mode,
            next,
            retry: self.jellyfin.error.is_some(),
        })
    }

    /// The provider currently selected for browsing.
    pub fn selected_provider(&self) -> Provider {
        if self.jellyfin.enabled {
            self.jellyfin.provider
        } else {
            Provider::Spotify
        }
    }

    pub fn catalog_scope(&self) -> CatalogScope {
        self.catalog_scope
    }

    pub(crate) fn shows_combined_catalog(&self) -> bool {
        self.catalog_scope() == CatalogScope::All && self.catalog_return.is_none()
    }

    /// Snapshot every configured catalog occurrence. Spotify has one
    /// app-scoped identity; each saved Jellyfin server/account is independent.
    pub fn catalog_sources(&self) -> Vec<CatalogSource> {
        let mut sources = vec![CatalogSource {
            stamp: ProviderStamp::Spotify,
            provider: Provider::Spotify,
            label: "Spotify".into(),
        }];
        sources.extend(self.jellyfin.servers.iter().map(|source| {
            let nickname = source.nickname.trim();
            CatalogSource {
                stamp: ProviderStamp::jellyfin(source),
                provider: Provider::Jellyfin,
                label: if nickname.is_empty() {
                    source.server_url.clone()
                } else {
                    nickname.to_owned()
                },
            }
        }));
        sources
    }

    pub(crate) fn select_provider(&mut self, provider: Provider) {
        self.catalog_return = None;
        self.catalog_forward = None;
        let leaving_offline = self.catalog_scope() == CatalogScope::Offline;
        self.set_catalog_scope(CatalogScope::Separate);
        self.jellyfin
            .select(provider, &self.applied_jellyfin_proxy());
        if leaving_offline
            && provider == Provider::Jellyfin
            && self.jellyfin.source.is_some()
            && self.jellyfin.rows.is_none()
        {
            self.jellyfin.browse(
                self.jellyfin.view.clone(),
                0,
                &self.applied_jellyfin_proxy(),
            );
            self.jellyfin.load_playlists(&self.applied_jellyfin_proxy());
        }
        self.activate_selected_provider();
    }

    fn catalog_destination_is_current(&self, destination: &CatalogDestination) -> bool {
        match destination {
            CatalogDestination::Spotify(page) => {
                self.selected_provider() == Provider::Spotify && self.page() == page
            }
            CatalogDestination::Jellyfin { source, view } => {
                self.selected_provider() == Provider::Jellyfin
                    && self
                        .jellyfin
                        .source
                        .as_ref()
                        .is_some_and(|current| current.same_identity(source))
                    && &self.jellyfin.view == view
            }
        }
    }

    fn enter_catalog_destination(&mut self, destination: CatalogDestination) {
        let edge = CatalogEdge {
            origin: self.catalog_page,
            destination: destination.clone(),
        };
        self.enter_catalog_edge(edge);
    }

    fn enter_catalog_edge(&mut self, edge: CatalogEdge) {
        let destination = edge.destination.clone();
        self.catalog_return = Some(edge);
        self.catalog_forward = None;
        match destination {
            CatalogDestination::Spotify(page) => {
                self.jellyfin
                    .select(Provider::Spotify, &self.applied_jellyfin_proxy());
                self.open(page);
            }
            CatalogDestination::Jellyfin { source, view } => {
                self.jellyfin
                    .select(Provider::Jellyfin, &self.applied_jellyfin_proxy());
                self.jellyfin
                    .open_source_view(*source, view, &self.applied_jellyfin_proxy());
            }
        }
    }

    pub(crate) fn can_return_to_composed_catalog(&self) -> bool {
        self.catalog_return
            .as_ref()
            .is_some_and(|edge| self.catalog_destination_is_current(&edge.destination))
    }

    pub(crate) fn can_reenter_catalog_destination(&self) -> bool {
        self.catalog_scope() == CatalogScope::All && self.catalog_forward.is_some()
    }

    fn return_to_composed_catalog(&mut self) -> bool {
        if !self.can_return_to_composed_catalog() {
            return false;
        }
        let edge = self
            .catalog_return
            .take()
            .expect("return edge checked above");
        self.catalog_page = edge.origin;
        self.catalog_forward = Some(edge);
        self.set_catalog_scope(CatalogScope::All);
        true
    }

    fn reenter_catalog_destination(&mut self) -> bool {
        let Some(edge) = self.catalog_forward.take() else {
            return false;
        };
        self.enter_catalog_edge(edge);
        true
    }

    /// Playback remains visible while another provider's catalog is open.
    /// Starting a song transfers output ownership; browsing never does.
    pub fn playback_now_playing(&self) -> Option<crate::app::NowPlaying> {
        self.now_playing()
            .filter(|now| !now.resuming || now.stamp.provider() == self.selected_provider())
    }

    /// The provider that owns an active or paused playback surface. A cold
    /// Spotify resume preview is not ownership while another catalog is open.
    pub fn playback_stamp(&self) -> Option<ProviderStamp> {
        if self.jellyfin_player.controls_output() {
            self.jellyfin_player
                .context()
                .map(|(source, _)| ProviderStamp::jellyfin(&source))
        } else {
            self.playback_now_playing().map(|now| now.stamp)
        }
    }

    pub fn playback_provider(&self) -> Option<Provider> {
        self.playback_stamp().map(|stamp| stamp.provider())
    }

    /// Describes the device menu for the provider that owns playback. With no
    /// playback yet, the selected catalog supplies the useful empty-state menu.
    pub fn player_device_control(&self) -> PlayerDeviceControl {
        let provider = self
            .playback_stamp()
            .map(|stamp| stamp.provider())
            .unwrap_or_else(|| self.selected_provider());
        match provider {
            Provider::Spotify => PlayerDeviceControl::SpotifyConnect,
            Provider::Jellyfin => PlayerDeviceControl::AudioOutput,
        }
    }

    pub fn provider_library(&self) -> Option<LibraryData> {
        use crate::{
            jellyfin::browser::{BrowserAction, View},
            model::Action,
        };
        if self.catalog_scope() == CatalogScope::Offline {
            return Some(self.offline_library_data());
        }
        if self.catalog_scope() == CatalogScope::All {
            return Some(self.combined_library());
        }
        if self.jellyfin.provider != Provider::Jellyfin {
            return None;
        }
        self.jellyfin.source.as_ref()?;
        let catalog = &self.jellyfin.catalog;
        let library = catalog.library.as_ref();
        let items = catalog
            .items
            .iter()
            .map(|item| self.jellyfin_library_item(item, catalog.kind))
            .collect();
        Some(LibraryData {
            items,
            recent_ranks: std::collections::HashMap::new(),
            load_more: None,
            collections: self
                .jellyfin
                .libraries
                .iter()
                .map(|lib| (lib.id.clone(), lib.name.clone()))
                .collect(),
            collection: library.map(|lib| lib.id.clone()),
            filter: catalog.filter.clone(),
            sort: catalog
                .sort
                .unwrap_or(crate::settings::LibrarySort::RecentlyPlayed),
            loading: catalog.busy,
            error: catalog.error.clone(),
            home: Action::Jellyfin(BrowserAction::Browse {
                view: View::Libraries,
                start: 0,
            }),
            home_selected: matches!(self.jellyfin.view, View::Libraries),
            shelf: match catalog.kind {
                crate::jellyfin::catalog::Kind::Artist => crate::settings::LibraryShelf::Artists,
                crate::jellyfin::catalog::Kind::Playlist => {
                    crate::settings::LibraryShelf::Playlists
                }
                _ => crate::settings::LibraryShelf::Albums,
            },
            shelves: vec![
                crate::settings::LibraryShelf::Albums,
                crate::settings::LibraryShelf::Artists,
                crate::settings::LibraryShelf::Playlists,
            ],
            sorts: vec![
                crate::settings::LibrarySort::Library,
                crate::settings::LibrarySort::RecentlyPlayed,
                crate::settings::LibrarySort::Name,
            ],
            sources: Vec::new(),
            source: None,
            source_order: false,
        })
    }

    fn combined_library(&self) -> LibraryData {
        use crate::{
            api::models::{join_names, pick_image},
            i18n::gettext,
            model::{Action, Page},
            settings::LibraryShelf,
        };

        let shelf = self.combined_library_shelf();
        let art = self.art_px(320.0);
        let mut items = Vec::new();
        let mut recent_ranks = std::collections::HashMap::new();
        let mut loading = false;
        let mut errors = Vec::new();
        let sources = self.catalog_sources();
        let selected_source = self
            .library_source
            .as_ref()
            .filter(|selected| sources.iter().any(|source| &source.stamp == *selected))
            .cloned();
        let include_spotify = selected_source
            .as_ref()
            .is_none_or(|source| *source == ProviderStamp::Spotify);

        if include_spotify {
            match shelf {
                LibraryShelf::Artists => {
                    for (rank, play) in self.recents_view.iter().enumerate() {
                        for artist in &play.track.artists {
                            if let Some(uri) = artist.uri.as_ref().filter(|uri| !uri.is_empty()) {
                                recent_ranks
                                    .entry(ItemReference::Spotify { uri: uri.clone() })
                                    .or_insert(rank);
                            }
                        }
                    }
                }
                _ => {
                    for (rank, uri) in self.recent_contexts.iter().enumerate() {
                        recent_ranks.insert(ItemReference::Spotify { uri: uri.clone() }, rank);
                    }
                }
            }
            match shelf {
                LibraryShelf::Playlists => {
                    match &self.library.playlists {
                        crate::model::Loadable::Loaded(playlists) => {
                            items.extend(playlists.iter().map(|playlist| LibraryItem {
                                reference: ItemReference::Spotify {
                                    uri: playlist.uri.clone(),
                                },
                                name: playlist.name.clone(),
                                subtitle: source_subtitle(playlist.owner_name(), "Spotify"),
                                artwork: pick_image(&playlist.images, art).map(str::to_owned),
                                open: Action::OpenCatalogResult(CatalogDestination::Spotify(
                                    Page::Playlist(playlist.id.clone()),
                                )),
                                play: Some(Action::PlayContext {
                                    uri: playlist.uri.clone(),
                                    offset_uri: None,
                                    offset_index: None,
                                }),
                                kind: MediaKind::Playlist,
                                menu: Vec::new(),
                                round: false,
                                selected: false,
                                current: self.playing_context_uri().as_deref()
                                    == Some(playlist.uri.as_str()),
                            }));
                        }
                        crate::model::Loadable::Loading | crate::model::Loadable::NotLoaded => {
                            loading = true
                        }
                        crate::model::Loadable::Failed(error) => {
                            errors.push(format!("Spotify: {error}"))
                        }
                    }
                    if let Some(user) = &self.user {
                        let uri = format!("spotify:user:{}:collection", user.id);
                        items.push(LibraryItem {
                            reference: ItemReference::Spotify { uri: uri.clone() },
                            name: gettext(self.locale, "Liked Songs").into_owned(),
                            subtitle: source_subtitle(&gettext(self.locale, "Playlist"), "Spotify"),
                            artwork: None,
                            open: Action::OpenCatalogResult(CatalogDestination::Spotify(
                                Page::LikedSongs,
                            )),
                            play: Some(Action::PlayContext {
                                uri: uri.clone(),
                                offset_uri: None,
                                offset_index: None,
                            }),
                            kind: MediaKind::Playlist,
                            menu: Vec::new(),
                            round: false,
                            selected: false,
                            current: self.playing_context_uri().as_deref() == Some(uri.as_str()),
                        });
                    }
                }
                LibraryShelf::Albums => {
                    items.extend(self.library.albums.items.iter().map(|saved| {
                        let album = &saved.album;
                        let artists =
                            join_names(album.artists.iter().map(|artist| artist.name.as_str()));
                        LibraryItem {
                            reference: ItemReference::Spotify {
                                uri: album.uri.clone(),
                            },
                            name: album.name.clone(),
                            subtitle: source_subtitle(&artists, "Spotify"),
                            artwork: pick_image(&album.images, art).map(str::to_owned),
                            open: Action::OpenCatalogResult(CatalogDestination::Spotify(
                                Page::Album(album.id.clone()),
                            )),
                            play: Some(Action::PlayContext {
                                uri: album.uri.clone(),
                                offset_uri: None,
                                offset_index: None,
                            }),
                            kind: MediaKind::Album,
                            menu: Vec::new(),
                            round: false,
                            selected: false,
                            current: self.playing_context_uri().as_deref()
                                == Some(album.uri.as_str()),
                        }
                    }));
                    loading |= self.library.albums.loading;
                    if let Some(error) = &self.library.albums.error {
                        errors.push(format!("Spotify: {error}"));
                    }
                }
                LibraryShelf::Artists => {
                    items.extend(self.library.artists.items.iter().map(|artist| LibraryItem {
                        reference: ItemReference::Spotify {
                            uri: artist.uri.clone(),
                        },
                        name: artist.name.clone(),
                        subtitle: source_subtitle(&gettext(self.locale, "Artist"), "Spotify"),
                        artwork: pick_image(&artist.images, art).map(str::to_owned),
                        open: Action::OpenCatalogResult(CatalogDestination::Spotify(Page::Artist(
                            artist.id.clone(),
                        ))),
                        play: Some(Action::PlayContext {
                            uri: artist.uri.clone(),
                            offset_uri: None,
                            offset_index: None,
                        }),
                        kind: MediaKind::Artist,
                        menu: Vec::new(),
                        round: true,
                        selected: false,
                        current: self.playing_context_uri().as_deref() == Some(artist.uri.as_str()),
                    }));
                    loading |= self.library.artists.loading;
                    if let Some(error) = &self.library.artists.error {
                        errors.push(format!("Spotify: {error}"));
                    }
                }
                LibraryShelf::Podcasts => unreachable!("combined Library has music shelves"),
            }
        }

        for source in &self.jellyfin.combined_library.sources {
            let stamp = ProviderStamp::jellyfin(&source.source);
            if selected_source
                .as_ref()
                .is_some_and(|selected| selected != &stamp)
            {
                continue;
            }
            loading |= source.loading;
            if let Some(error) = &source.error {
                errors.push(format!("{}: {error}", source.source.nickname));
            }
            items.extend(source.items.iter().flatten().map(|catalog_item| {
                let recent_rank = catalog_item.details.recent_rank;
                let mut item = self.jellyfin_search_item(
                    &source.source,
                    catalog_item,
                    self.jellyfin.combined_library.kind,
                );
                if let Some(rank) = recent_rank {
                    recent_ranks.insert(item.reference.clone(), rank);
                }
                item.subtitle = source_subtitle(&item.subtitle, &source.source.nickname);
                if item.play.is_none()
                    && let crate::model::Action::OpenCatalogResult(CatalogDestination::Jellyfin {
                        view,
                        ..
                    }) = &item.open
                {
                    item.play = Some(crate::model::Action::Jellyfin(
                        crate::jellyfin::browser::BrowserAction::PlayAlbumAt {
                            source: source.source.clone(),
                            view: view.clone(),
                        },
                    ));
                }
                item
            }));
        }

        let supported_sorts = COMBINED_LIBRARY_SORTS.to_vec();
        let sort = self.combined_library_sort(shelf);
        let load_more = match shelf {
            LibraryShelf::Albums
                if include_spotify
                    && self.library.albums.error.is_none()
                    && self.library.albums.can_load_more() =>
            {
                Some(Action::LoadMore(Page::Albums))
            }
            LibraryShelf::Artists
                if include_spotify
                    && self.library.artists.error.is_none()
                    && self.library.artists.can_load_more() =>
            {
                Some(Action::LoadMore(Page::Artists))
            }
            _ => None,
        };
        LibraryData {
            items,
            recent_ranks,
            load_more,
            collections: Vec::new(),
            collection: None,
            filter: self.library.filter.clone(),
            sort,
            loading,
            error: (!errors.is_empty()).then(|| errors.join("\n")),
            home: Action::Open(Page::Home),
            home_selected: self.catalog_return.is_none() && self.catalog_page == CatalogPage::Home,
            shelf,
            shelves: vec![
                LibraryShelf::Albums,
                LibraryShelf::Artists,
                LibraryShelf::Playlists,
            ],
            sorts: supported_sorts,
            sources,
            source: selected_source,
            source_order: true,
        }
    }

    pub fn jellyfin_selected(&self) -> bool {
        self.jellyfin.enabled && self.jellyfin.provider == Provider::Jellyfin
    }

    fn combined_library_sort(
        &self,
        shelf: crate::settings::LibraryShelf,
    ) -> crate::settings::LibrarySort {
        let selected = crate::ui::sidebar::selected_sort(self, shelf);
        if COMBINED_LIBRARY_SORTS.contains(&selected) {
            selected
        } else {
            crate::settings::LibrarySort::RecentlyPlayed
        }
    }

    fn combined_library_shelf(&self) -> crate::settings::LibraryShelf {
        match self.jellyfin.combined_library.kind {
            MediaKind::Artist => crate::settings::LibraryShelf::Artists,
            MediaKind::Playlist => crate::settings::LibraryShelf::Playlists,
            _ => crate::settings::LibraryShelf::Albums,
        }
    }

    pub fn jellyfin_library_item(
        &self,
        item: &crate::jellyfin::Item,
        kind: crate::jellyfin::catalog::Kind,
    ) -> LibraryItem {
        use crate::{
            jellyfin::{
                browser::{BrowserAction, View},
                catalog::{Kind, Query},
            },
            model::Action,
        };
        let source = self
            .jellyfin
            .source
            .as_ref()
            .expect("provider metadata requires a source");
        let library = self.jellyfin.catalog.library.as_ref();
        let library_id = library
            .map(|library| library.id.clone())
            .unwrap_or_default();
        let search_library = match &self.jellyfin.view {
            View::Search { library, .. } => library.clone(),
            _ => library.map(|library| library.id.clone()),
        };
        let name = item.name.clone().unwrap_or_else(|| "Untitled".into());
        let view = match kind {
            Kind::Artist => View::Catalog {
                query: Query::ArtistAlbums {
                    library: search_library.clone(),
                    artist: item.id.clone(),
                },
                name: name.clone(),
            },
            Kind::Playlist => View::Catalog {
                query: Query::PlaylistSongs {
                    playlist: item.id.clone(),
                },
                name: name.clone(),
            },
            Kind::Song => View::Tracks {
                library_id,
                library_name: library.map(|lib| lib.name.clone()).unwrap_or_default(),
                album_id: item.album_id.clone().unwrap_or_else(|| item.id.clone()),
                name: item.album.clone().unwrap_or_else(|| name.clone()),
            },
            Kind::Album => View::Tracks {
                library_id,
                library_name: library.map(|lib| lib.name.clone()).unwrap_or_default(),
                album_id: item.id.clone(),
                name: name.clone(),
            },
        };
        let play = if kind == Kind::Song {
            Action::Jellyfin(BrowserAction::PlayItem {
                source: source.clone(),
                item: Box::new(item.clone()),
                context: item.id.clone(),
                query: None,
                index: None,
            })
        } else {
            let play_view = if kind == Kind::Artist {
                View::Catalog {
                    query: Query::ArtistSongs {
                        library: search_library,
                        artist: item.id.clone(),
                    },
                    name: name.clone(),
                }
            } else {
                view.clone()
            };
            Action::Jellyfin(BrowserAction::PlayAlbum(play_view))
        };
        let context = self.jellyfin_player.context();
        let reference = ItemReference::Jellyfin {
            source: source.id.clone(),
            account: source.user_id.clone(),
            item: item.id.clone(),
        };
        let mut menu = Vec::new();
        if kind == Kind::Playlist {
            menu.push((
                "Rename playlist".into(),
                Action::ShowDialog(crate::model::Dialog::RenamePlaylist {
                    target: reference.clone(),
                    name: name.clone(),
                }),
            ));
            if item.details.can_delete != Some(false) {
                menu.push((
                    "Delete playlist".into(),
                    Action::ShowDialog(crate::model::Dialog::ConfirmDeletePlaylist {
                        id: item.id.clone(),
                        name: name.clone(),
                        owned: true,
                    }),
                ));
            }
        }
        LibraryItem {
            menu,
            reference: ItemReference::Jellyfin {
                source: source.id.clone(),
                account: source.user_id.clone(),
                item: item.id.clone(),
            },
            name,
            subtitle: if kind == Kind::Artist {
                "Artist".into()
            } else if kind == Kind::Playlist {
                "Playlist".into()
            } else {
                item.artists.join(", ")
            },
            artwork: crate::jellyfin::artwork::Reference::for_item(source, item)
                .map(|art| art.uri()),
            open: Action::Jellyfin(BrowserAction::Browse { view, start: 0 }),
            play: Some(play),
            kind,
            round: kind == Kind::Artist,
            selected: self.jellyfin.view.context_id() == Some(item.id.as_str()),
            current: self.jellyfin_player.controls_output()
                && context.as_ref().is_some_and(|(current, context)| {
                    current.same_identity(source) && context == &item.id
                }),
        }
    }

    pub fn jellyfin_search_item(
        &self,
        source: &crate::jellyfin::browser::Source,
        item: &crate::jellyfin::Item,
        kind: crate::jellyfin::catalog::Kind,
    ) -> LibraryItem {
        use crate::{
            jellyfin::{
                browser::{BrowserAction, View},
                catalog::{Kind, Query},
            },
            model::Action,
        };
        let name = item.name.clone().unwrap_or_else(|| "Untitled".into());
        let view = match kind {
            Kind::Artist => View::Catalog {
                query: Query::ArtistAlbums {
                    library: None,
                    artist: item.id.clone(),
                },
                name: name.clone(),
            },
            Kind::Playlist => View::Catalog {
                query: Query::PlaylistSongs {
                    playlist: item.id.clone(),
                },
                name: name.clone(),
            },
            Kind::Song => View::Tracks {
                library_id: String::new(),
                library_name: String::new(),
                album_id: item.album_id.clone().unwrap_or_else(|| item.id.clone()),
                name: item.album.clone().unwrap_or_else(|| name.clone()),
            },
            Kind::Album => View::Tracks {
                library_id: String::new(),
                library_name: String::new(),
                album_id: item.id.clone(),
                name: name.clone(),
            },
        };
        let play = (kind == Kind::Song).then(|| {
            Action::Jellyfin(BrowserAction::PlayItem {
                source: source.clone(),
                item: Box::new(item.clone()),
                context: "combined-search".into(),
                query: Some(Query::Search {
                    library: None,
                    term: self.jellyfin.combined_search.term.clone(),
                    kind,
                }),
                index: None,
            })
        });
        let context = self.jellyfin_player.context();
        LibraryItem {
            reference: ItemReference::Jellyfin {
                source: source.id.clone(),
                account: source.user_id.clone(),
                item: item.id.clone(),
            },
            name,
            subtitle: match kind {
                Kind::Artist => "Artist".into(),
                Kind::Playlist => "Playlist".into(),
                _ => item.artists.join(", "),
            },
            artwork: crate::jellyfin::artwork::Reference::for_item(source, item)
                .map(|art| art.uri()),
            open: Action::OpenCatalogResult(CatalogDestination::Jellyfin {
                source: Box::new(source.clone()),
                view,
            }),
            play,
            kind,
            menu: Vec::new(),
            round: kind == Kind::Artist,
            selected: false,
            current: self.jellyfin_player.controls_output()
                && context.as_ref().is_some_and(|(current, context)| {
                    current.same_identity(source) && context == &item.id
                }),
        }
    }

    pub fn jellyfin_home_item(
        &self,
        source: &crate::jellyfin::browser::Source,
        item: &crate::jellyfin::Item,
        kind: crate::jellyfin::catalog::Kind,
    ) -> LibraryItem {
        let mut card = self.jellyfin_search_item(source, item, kind);
        if kind == crate::jellyfin::catalog::Kind::Song {
            card.play = Some(crate::model::Action::Jellyfin(
                crate::jellyfin::browser::BrowserAction::PlayItem {
                    source: source.clone(),
                    item: Box::new(item.clone()),
                    context: "combined-home".into(),
                    query: None,
                    index: None,
                },
            ));
        }
        card
    }

    pub fn jellyfin_home_library_item(
        &self,
        source: &crate::jellyfin::browser::Source,
        library: &crate::jellyfin::MusicLibrary,
    ) -> LibraryItem {
        use crate::jellyfin::browser::View;

        LibraryItem {
            reference: ItemReference::Jellyfin {
                source: source.id.clone(),
                account: source.user_id.clone(),
                item: library.id.clone(),
            },
            name: library.name.clone(),
            subtitle: "Music library".into(),
            artwork: crate::jellyfin::artwork::Reference::for_library(source, library)
                .map(|art| art.uri()),
            open: crate::model::Action::OpenCatalogResult(CatalogDestination::Jellyfin {
                source: Box::new(source.clone()),
                view: View::Albums {
                    library_id: library.id.clone(),
                    name: library.name.clone(),
                },
            }),
            play: None,
            menu: Vec::new(),
            kind: MediaKind::Album,
            round: false,
            selected: false,
            current: false,
        }
    }

    #[cfg(test)]
    pub(crate) fn combined_jellyfin_home_items(
        &self,
        kind: crate::jellyfin::catalog::Kind,
    ) -> Vec<LibraryItem> {
        use crate::jellyfin::{browser::Rows, catalog::Kind};
        self.jellyfin
            .combined_home
            .sources
            .iter()
            .filter_map(|entry| match (&entry.rows, kind) {
                (Some(Rows::Home { recently_added, .. }), Kind::Album) => {
                    Some((&entry.source, recently_added.items.as_slice()))
                }
                _ => None,
            })
            .flat_map(|(source, items)| {
                items
                    .iter()
                    .map(|item| self.jellyfin_home_item(source, item, kind))
            })
            .collect()
    }

    pub fn spotify_search_items(
        &self,
        results: &crate::api::models::SearchResults,
        filter: crate::model::SearchFilter,
    ) -> Vec<LibraryItem> {
        use crate::{
            api::models::{join_names, pick_image},
            model::{Action, Page, SearchFilter},
        };

        let limit = if filter == SearchFilter::All { 1 } else { 12 };
        let mut items = Vec::new();
        if matches!(filter, SearchFilter::All | SearchFilter::Songs)
            && let Some(page) = &results.tracks
        {
            items.extend(page.items.iter().take(limit).map(|track| {
                let uri = track.uri.clone();
                let album = track.album.as_ref();
                LibraryItem {
                    reference: ItemReference::Spotify { uri: uri.clone() },
                    name: track.name.clone(),
                    subtitle: join_names(track.artists.iter().map(|artist| artist.name.as_str())),
                    artwork: album
                        .and_then(|album| pick_image(&album.images, self.art_px(320.0)))
                        .map(str::to_owned),
                    open: album.map_or_else(
                        || Action::PlayUris {
                            uris: vec![uri.clone()],
                            index: 0,
                        },
                        |album| {
                            Action::OpenCatalogResult(CatalogDestination::Spotify(Page::Album(
                                album.id.clone(),
                            )))
                        },
                    ),
                    play: Some(Action::PlayUris {
                        uris: vec![uri],
                        index: 0,
                    }),
                    kind: MediaKind::Song,
                    menu: Vec::new(),
                    round: false,
                    selected: false,
                    current: self.now_playing().is_some_and(|now| now.uri == track.uri),
                }
            }));
        }
        if matches!(filter, SearchFilter::All | SearchFilter::Artists)
            && let Some(page) = &results.artists
        {
            items.extend(page.items.iter().take(limit).map(|artist| LibraryItem {
                reference: ItemReference::Spotify {
                    uri: artist.uri.clone(),
                },
                name: artist.name.clone(),
                subtitle: "Artist".into(),
                artwork: pick_image(&artist.images, self.art_px(320.0)).map(str::to_owned),
                open: Action::OpenCatalogResult(CatalogDestination::Spotify(Page::Artist(
                    artist.id.clone(),
                ))),
                play: Some(Action::PlayContext {
                    uri: artist.uri.clone(),
                    offset_uri: None,
                    offset_index: None,
                }),
                kind: MediaKind::Artist,
                menu: Vec::new(),
                round: true,
                selected: false,
                current: self.playing_context_uri().as_deref() == Some(artist.uri.as_str()),
            }));
        }
        if matches!(filter, SearchFilter::All | SearchFilter::Albums)
            && let Some(page) = &results.albums
        {
            items.extend(page.items.iter().take(limit).map(|album| LibraryItem {
                reference: ItemReference::Spotify {
                    uri: album.uri.clone(),
                },
                name: album.name.clone(),
                subtitle: join_names(album.artists.iter().map(|artist| artist.name.as_str())),
                artwork: pick_image(&album.images, self.art_px(320.0)).map(str::to_owned),
                open: Action::OpenCatalogResult(CatalogDestination::Spotify(Page::Album(
                    album.id.clone(),
                ))),
                play: Some(Action::PlayContext {
                    uri: album.uri.clone(),
                    offset_uri: None,
                    offset_index: None,
                }),
                kind: MediaKind::Album,
                menu: Vec::new(),
                round: false,
                selected: false,
                current: self.playing_context_uri().as_deref() == Some(album.uri.as_str()),
            }));
        }
        if matches!(filter, SearchFilter::All | SearchFilter::Playlists)
            && let Some(page) = &results.playlists
        {
            items.extend(page.items.iter().take(limit).map(|playlist| LibraryItem {
                reference: ItemReference::Spotify {
                    uri: playlist.uri.clone(),
                },
                name: playlist.name.clone(),
                subtitle: playlist.owner_name().to_owned(),
                artwork: pick_image(&playlist.images, self.art_px(320.0)).map(str::to_owned),
                open: Action::OpenCatalogResult(CatalogDestination::Spotify(Page::Playlist(
                    playlist.id.clone(),
                ))),
                play: Some(Action::PlayContext {
                    uri: playlist.uri.clone(),
                    offset_uri: None,
                    offset_index: None,
                }),
                kind: MediaKind::Playlist,
                menu: Vec::new(),
                round: false,
                selected: false,
                current: self.playing_context_uri().as_deref() == Some(playlist.uri.as_str()),
            }));
        }
        items
    }

    pub(crate) fn submit_provider_search(&mut self, query: String) {
        let library = match &self.jellyfin.view {
            crate::jellyfin::browser::View::Search { library, .. } => library.clone(),
            _ => None,
        };
        let view = crate::jellyfin::browser::View::Search {
            library,
            term: query.trim().to_owned(),
            kind: self.jellyfin.search_kind,
        };
        self.jellyfin
            .browse(view, 0, &self.applied_jellyfin_proxy());
    }

    pub(crate) fn apply_provider_navigation(&mut self, action: &crate::model::Action) -> bool {
        use crate::{
            jellyfin::{browser::View, catalog::Kind},
            model::{Action, Page, SearchFilter},
        };
        if self.catalog_scope() == CatalogScope::Offline && self.apply_offline_navigation(action) {
            return true;
        }
        if let Action::OpenCatalogResult(destination) = action {
            self.enter_catalog_destination(destination.clone());
            return true;
        }
        if matches!(action, Action::Back) && self.return_to_composed_catalog() {
            return true;
        }
        if matches!(action, Action::Forward)
            && self.catalog_scope() == CatalogScope::All
            && self.reenter_catalog_destination()
        {
            return true;
        }
        if self.catalog_scope() == CatalogScope::All
            && self.catalog_return.is_some()
            && matches!(
                action,
                Action::Open(Page::Home | Page::Search)
                    | Action::FocusSearch
                    | Action::Search(_)
                    | Action::SetSearchFilter(_)
            )
        {
            self.catalog_return = None;
            self.catalog_forward = None;
        }
        if self.catalog_scope() == CatalogScope::All && self.catalog_return.is_none() {
            match action {
                Action::Open(Page::Search) | Action::FocusSearch => {
                    self.catalog_page = CatalogPage::Search;
                    if matches!(action, Action::FocusSearch) {
                        self.search.focus_requested = true;
                    }
                    return true;
                }
                Action::Search(query) => {
                    self.catalog_page = CatalogPage::Search;
                    self.catalog_forward = None;
                    let typed = query == &self.search.query;
                    self.search.query = query.clone();
                    self.jellyfin.search_input = query.clone();
                    self.search.typed_at = None;
                    if typed && let Some(uri) = crate::link::parse(query) {
                        self.actions.push(Action::OpenLink(uri));
                        return true;
                    }
                    if typed {
                        self.submit_typed_search(query.trim().to_owned());
                    } else {
                        self.search.edit_run += 1;
                        self.run_search(query.trim().to_owned());
                    }
                    if matches!(
                        self.search.filter,
                        SearchFilter::Podcasts | SearchFilter::Episodes
                    ) {
                        self.jellyfin.clear_combined_search(query.clone());
                    } else {
                        self.jellyfin.search_all(
                            query.clone(),
                            self.jellyfin.search_kind,
                            &self.applied_jellyfin_proxy(),
                        );
                    }
                    return true;
                }
                Action::SetSearchFilter(filter) => {
                    self.catalog_page = CatalogPage::Search;
                    self.catalog_forward = None;
                    self.search.filter = *filter;
                    self.jellyfin.search_kind = match filter {
                        SearchFilter::Songs => Some(Kind::Song),
                        SearchFilter::Artists => Some(Kind::Artist),
                        SearchFilter::Albums => Some(Kind::Album),
                        SearchFilter::Playlists => Some(Kind::Playlist),
                        _ => None,
                    };
                    if matches!(filter, SearchFilter::Podcasts | SearchFilter::Episodes) {
                        self.jellyfin
                            .clear_combined_search(self.search.query.clone());
                    } else {
                        self.jellyfin.search_all(
                            self.search.query.clone(),
                            self.jellyfin.search_kind,
                            &self.applied_jellyfin_proxy(),
                        );
                    }
                    return true;
                }
                Action::Open(Page::Home) => {
                    self.catalog_page = CatalogPage::Home;
                    self.ensure_combined_home_loaded(false);
                    return true;
                }
                Action::Open(page) => {
                    self.enter_catalog_destination(CatalogDestination::Spotify(page.clone()));
                    return true;
                }
                Action::Back | Action::Forward => {
                    return true;
                }
                _ => {}
            }
        }
        if let Action::OpenProviderArtist {
            artist,
            name,
            library,
        } = action
        {
            match artist {
                ItemReference::Spotify { uri } => {
                    if let Some(Page::Artist(id)) = Page::from_uri(uri) {
                        if self.jellyfin.provider != Provider::Spotify {
                            self.select_provider(Provider::Spotify);
                        }
                        self.open(Page::Artist(id));
                    }
                }
                ItemReference::Jellyfin {
                    source,
                    account,
                    item,
                } => {
                    if !self
                        .jellyfin
                        .source
                        .as_ref()
                        .is_some_and(|current| current.id == *source && current.user_id == *account)
                    {
                        self.toast_error("Jellyfin account changed. Open the song again.");
                        return true;
                    }
                    if self.jellyfin.provider != Provider::Jellyfin {
                        self.select_provider(Provider::Jellyfin);
                    }
                    self.jellyfin.browse(
                        View::Catalog {
                            query: crate::jellyfin::catalog::Query::ArtistAlbums {
                                library: library.clone(),
                                artist: item.clone(),
                            },
                            name: name.clone(),
                        },
                        0,
                        &self.applied_jellyfin_proxy(),
                    );
                }
            }
            return true;
        }
        if let Action::AddProviderPlaylist {
            playlist:
                ItemReference::Jellyfin {
                    source,
                    account,
                    item: playlist,
                },
            item:
                ItemReference::Jellyfin {
                    source: item_source,
                    account: item_account,
                    item,
                },
        } = action
        {
            if source == item_source
                && account == item_account
                && let Some(current) = self
                    .jellyfin
                    .source
                    .clone()
                    .filter(|current| &current.id == source && &current.user_id == account)
            {
                self.jellyfin.edit(
                    current,
                    crate::jellyfin::browser::PlaylistEdit::Add {
                        id: playlist.clone(),
                        items: vec![item.clone()],
                    },
                    &self.applied_jellyfin_proxy(),
                );
            } else {
                self.toast_error("Jellyfin account changed. Open the song again.");
            }
            return true;
        }
        if let Action::RenameProviderPlaylist {
            target:
                ItemReference::Jellyfin {
                    source,
                    account,
                    item,
                },
            name,
        } = action
        {
            if let Some(current) = self
                .jellyfin
                .source
                .clone()
                .filter(|current| &current.id == source && &current.user_id == account)
            {
                self.jellyfin.edit(
                    current,
                    crate::jellyfin::browser::PlaylistEdit::Rename {
                        id: item.clone(),
                        name: name.clone(),
                    },
                    &self.applied_jellyfin_proxy(),
                );
            } else {
                self.toast_error("Jellyfin account changed. Open the playlist again.");
            }
            return true;
        }
        if self.jellyfin_selected()
            && self.jellyfin.dialog_source.is_none()
            && let Action::CreatePlaylist {
                name,
                public,
                add_uris,
            } = action
        {
            if let Some(source) = self.jellyfin.source.clone() {
                self.jellyfin.edit(
                    source,
                    crate::jellyfin::browser::PlaylistEdit::Create {
                        name: name.clone(),
                        public: *public,
                        items: add_uris.clone(),
                    },
                    &self.applied_jellyfin_proxy(),
                );
            } else {
                self.toast_error("Connect to Jellyfin before creating a playlist.");
            }
            return true;
        }
        if let Some(source) = self.jellyfin.dialog_source.clone() {
            let edit = match action {
                Action::CreatePlaylist {
                    name,
                    public,
                    add_uris,
                } => Some(crate::jellyfin::browser::PlaylistEdit::Create {
                    name: name.clone(),
                    public: *public,
                    items: add_uris.clone(),
                }),
                Action::DeletePlaylist(id) => {
                    Some(crate::jellyfin::browser::PlaylistEdit::Delete { id: id.clone() })
                }
                _ => None,
            };
            if let Some(edit) = edit {
                if self
                    .jellyfin
                    .source
                    .as_ref()
                    .is_some_and(|current| current.same_identity(&source))
                {
                    self.jellyfin
                        .edit(source, edit, &self.applied_jellyfin_proxy());
                } else {
                    self.toast_error("Jellyfin account changed. Open the playlist again.");
                }
                return true;
            }
        }
        if matches!(action, Action::ShowDialog(_)) {
            self.jellyfin.dialog_source = self
                .jellyfin_selected()
                .then(|| self.jellyfin.source.clone())
                .flatten();
        }
        if matches!(action, Action::CloseDialog) {
            self.jellyfin.dialog_source = None;
        }
        if !self.jellyfin_selected() {
            return false;
        }
        match action {
            Action::Open(Page::Home) => {
                self.jellyfin
                    .browse(View::Libraries, 0, &self.applied_jellyfin_proxy())
            }
            Action::Open(Page::Settings) => {
                self.jellyfin
                    .browse(View::Settings, 0, &self.applied_jellyfin_proxy())
            }
            Action::Open(Page::Search) | Action::FocusSearch => {
                if matches!(action, Action::FocusSearch) {
                    self.search.focus_requested = true;
                }
                if !self.global_search_presentation().page_active {
                    self.submit_provider_search(self.jellyfin.search_input.clone());
                }
            }
            Action::Search(query) => {
                self.jellyfin.search_input = query.clone();
                self.submit_provider_search(query.clone());
            }
            Action::SetSearchFilter(filter) => {
                self.jellyfin.search_kind = match filter {
                    SearchFilter::Songs => Some(Kind::Song),
                    SearchFilter::Artists => Some(Kind::Artist),
                    SearchFilter::Albums => Some(Kind::Album),
                    SearchFilter::Playlists => Some(Kind::Playlist),
                    _ => None,
                };
                self.submit_provider_search(self.jellyfin.search_input.clone());
            }
            Action::Back | Action::Forward => self.jellyfin.navigate_history(
                matches!(action, Action::Back),
                &self.applied_jellyfin_proxy(),
            ),
            Action::EndSearchRun => {}
            _ => return false,
        }
        true
    }

    pub(crate) fn tick_global_search(
        &mut self,
        ctx: &egui::Context,
        debounce: std::time::Duration,
    ) {
        if self.catalog_scope() == CatalogScope::Offline {
            return;
        }
        if self.catalog_scope() == CatalogScope::All {
            let Some(typed) = self.search.typed_at else {
                return;
            };
            if typed.elapsed() < debounce {
                ctx.request_repaint_after(debounce - typed.elapsed());
                return;
            }
            self.search.typed_at = None;
            let query = self.search.query.trim().to_owned();
            if crate::link::parse(&query).is_none() {
                self.run_typed_search(query.clone());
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
            return;
        }
        let typed = match self.selected_provider() {
            Provider::Spotify => self.search.typed_at,
            Provider::Jellyfin => self.jellyfin.search_typed_at,
        };
        let Some(typed) = typed else {
            return;
        };
        if typed.elapsed() < debounce {
            ctx.request_repaint_after(debounce - typed.elapsed());
            return;
        }
        match self.selected_provider() {
            Provider::Spotify => {
                self.search.typed_at = None;
                let query = self.search.query.trim().to_string();
                // A pasted link waits for Enter rather than being searched
                // for as words.
                if crate::link::parse(&query).is_none() {
                    self.run_typed_search(query);
                }
            }
            Provider::Jellyfin => {
                self.jellyfin.search_typed_at = None;
                self.submit_provider_search(self.jellyfin.search_input.clone());
            }
        }
    }

    pub(crate) fn apply_provider_library(&mut self, action: LibraryAction) {
        if self.catalog_scope() == CatalogScope::Offline {
            self.apply_offline_library(action);
            return;
        }
        if self.catalog_scope() == CatalogScope::All {
            match action {
                LibraryAction::Shelf(shelf) => {
                    let current_shelf = self.combined_library_shelf();
                    let sort = self.combined_library_sort(current_shelf);
                    if sort.supports(shelf) {
                        self.actions
                            .push(crate::model::Action::SetLibrarySort { shelf, sort });
                    }
                    let kind = match shelf {
                        crate::settings::LibraryShelf::Artists => MediaKind::Artist,
                        crate::settings::LibraryShelf::Playlists => MediaKind::Playlist,
                        _ => MediaKind::Album,
                    };
                    self.jellyfin
                        .load_all_library(kind, false, &self.applied_jellyfin_proxy());
                }
                LibraryAction::Filter(value) => self.library.filter = value,
                LibraryAction::Sort(sort) => {
                    self.actions.push(crate::model::Action::SetLibrarySort {
                        shelf: self.combined_library_shelf(),
                        sort,
                    })
                }
                LibraryAction::Source(source) => self.library_source = source,
                LibraryAction::Refresh => self.jellyfin.load_all_library(
                    self.jellyfin.combined_library.kind,
                    true,
                    &self.applied_jellyfin_proxy(),
                ),
                LibraryAction::Collection(_) => {}
            }
            return;
        }
        if self.jellyfin.provider != Provider::Jellyfin {
            return;
        }
        match action {
            LibraryAction::Shelf(shelf) => {
                let kind = match shelf {
                    crate::settings::LibraryShelf::Artists => {
                        crate::jellyfin::catalog::Kind::Artist
                    }
                    crate::settings::LibraryShelf::Playlists => {
                        crate::jellyfin::catalog::Kind::Playlist
                    }
                    _ => crate::jellyfin::catalog::Kind::Album,
                };
                self.jellyfin
                    .set_shelf(kind, &self.applied_jellyfin_proxy());
            }
            LibraryAction::Filter(value) => self.jellyfin.catalog.filter = value,
            LibraryAction::Sort(value)
                if matches!(
                    value,
                    crate::settings::LibrarySort::Name
                        | crate::settings::LibrarySort::Library
                        | crate::settings::LibrarySort::RecentlyPlayed
                ) =>
            {
                self.jellyfin.catalog.sort = Some(value)
            }
            LibraryAction::Collection(id) => self
                .apply_jellyfin_action(crate::jellyfin::browser::BrowserAction::SelectLibrary(id)),
            LibraryAction::Source(_) => {}
            LibraryAction::Refresh => {
                if let Some(library) = self.jellyfin.catalog.library.clone() {
                    let filter = self.jellyfin.catalog.filter.clone();
                    let sort = self.jellyfin.catalog.sort;
                    self.jellyfin
                        .select_catalog(library, &self.applied_jellyfin_proxy());
                    self.jellyfin.catalog.filter = filter;
                    self.jellyfin.catalog.sort = sort;
                }
            }
            _ => {}
        }
    }
}

fn source_subtitle(subtitle: &str, source: &str) -> String {
    if subtitle.trim().is_empty() {
        source.to_owned()
    } else {
        format!("{subtitle} • {source}")
    }
}

/// Stable playback and presentation ownership. Spotify has one app-scoped
/// identity; Jellyfin ownership includes the server and account that can
/// resolve the entry. This stamp is safe to retain in UI state because it
/// contains no credential or transport URL.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProviderStamp {
    Spotify,
    Jellyfin { source: String, account: String },
}

impl ProviderStamp {
    pub fn provider(&self) -> Provider {
        match self {
            Self::Spotify => Provider::Spotify,
            Self::Jellyfin { .. } => Provider::Jellyfin,
        }
    }

    pub fn jellyfin(source: &crate::jellyfin::browser::Source) -> Self {
        Self::Jellyfin {
            source: source.id.clone(),
            account: source.user_id.clone(),
        }
    }
}

/// One manually queued local-playback occurrence. The provider-native payload
/// is retained so a handoff never has to reinterpret an ID through whichever
/// catalog happens to be open. Jellyfin credentials and transport URLs are
/// deliberately excluded; the saved source/account stamp must resolve through
/// the configured providers before playback can start.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "provider", rename_all = "snake_case")]
pub enum ProviderQueueItem {
    Spotify {
        item: crate::api::models::PlayableItem,
    },
    Jellyfin {
        source: String,
        account: String,
        item: crate::jellyfin::Item,
    },
}

/// The provider-owned context that continues after the shared manual queue.
/// Unlike a manual occurrence, this is replaced whenever the listener presses
/// Play on another album, playlist, artist or radio. Payloads contain only the
/// provider-native data needed to present and resume the next unplayed rows;
/// credentials and transport URLs remain in provider configuration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "provider", rename_all = "snake_case")]
pub enum ProviderContinuation {
    Spotify {
        context_uri: Option<String>,
        shuffle: bool,
        rows: Vec<crate::api::models::PlayableItem>,
    },
    Jellyfin {
        source: String,
        account: String,
        context: String,
        query: Option<crate::jellyfin::catalog::Query>,
        rows: Vec<crate::jellyfin::Item>,
        #[serde(default)]
        local_only: bool,
    },
}

impl ProviderContinuation {
    pub fn spotify(
        context_uri: Option<String>,
        shuffle: bool,
        rows: Vec<crate::api::models::PlayableItem>,
    ) -> Self {
        Self::Spotify {
            context_uri,
            shuffle,
            rows,
        }
    }

    pub fn jellyfin(
        source: &crate::jellyfin::browser::Source,
        context: String,
        query: Option<crate::jellyfin::catalog::Query>,
        rows: Vec<crate::jellyfin::Item>,
        local_only: bool,
    ) -> Self {
        Self::Jellyfin {
            source: source.id.clone(),
            account: source.user_id.clone(),
            context,
            query,
            rows,
            local_only,
        }
    }

    pub fn stamp(&self) -> ProviderStamp {
        match self {
            Self::Spotify { .. } => ProviderStamp::Spotify,
            Self::Jellyfin {
                source, account, ..
            } => ProviderStamp::Jellyfin {
                source: source.clone(),
                account: account.clone(),
            },
        }
    }

    pub fn contains_index(&self, index: usize) -> bool {
        match self {
            Self::Spotify { rows, .. } => rows.get(index).is_some(),
            Self::Jellyfin { rows, .. } => rows.get(index).is_some(),
        }
    }
}

impl ProviderQueueItem {
    pub fn spotify(item: crate::api::models::PlayableItem) -> Self {
        Self::Spotify { item }
    }

    pub fn jellyfin(
        source: &crate::jellyfin::browser::Source,
        item: crate::jellyfin::Item,
    ) -> Self {
        Self::Jellyfin {
            source: source.id.clone(),
            account: source.user_id.clone(),
            item,
        }
    }

    pub fn stamp(&self) -> ProviderStamp {
        match self {
            Self::Spotify { .. } => ProviderStamp::Spotify,
            Self::Jellyfin {
                source, account, ..
            } => ProviderStamp::Jellyfin {
                source: source.clone(),
                account: account.clone(),
            },
        }
    }

    pub fn reference(&self) -> ItemReference {
        match self {
            Self::Spotify { item } => ItemReference::Spotify {
                uri: item.uri().to_owned(),
            },
            Self::Jellyfin {
                source,
                account,
                item,
            } => ItemReference::Jellyfin {
                source: source.clone(),
                account: account.clone(),
                item: item.id.clone(),
            },
        }
    }
}

pub(crate) mod detail;
pub use detail::ProviderRowActions;
pub(crate) mod playback;
pub(crate) use playback::QueueItemLifecycle;
pub mod queue;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disc_grouping_defaults_missing_numbers_to_the_first_disc() {
        assert!(!has_multiple_discs([None, Some(1), Some(0)]));
        assert!(has_multiple_discs([None, Some(2)]));
        assert!(has_multiple_discs([Some(2), Some(3)]));
    }

    #[test]
    fn queued_jellyfin_items_retain_account_identity_without_a_server_url() {
        let source = crate::jellyfin::browser::Source {
            id: "home".into(),
            nickname: "Living room".into(),
            server_url: "https://media.invalid".into(),
            server_id: "server".into(),
            user_id: "listener".into(),
            device_id: "device".into(),
        };
        let item = crate::jellyfin::Item {
            id: "track".into(),
            name: Some("Song".into()),
            album: None,
            album_id: None,
            artists: Vec::new(),
            artist_items: Vec::new(),
            run_time_ticks: None,
            index_number: None,
            parent_index_number: None,
            container: None,
            media_streams: None,
            media_sources: None,
            image_tags: None,
            album_primary_image_tag: None,
            details: Default::default(),
        };
        let queued = ProviderQueueItem::jellyfin(&source, item);
        let json = serde_json::to_string(&queued).unwrap();
        assert!(!json.contains("media.invalid"));
        assert_eq!(
            serde_json::from_str::<ProviderQueueItem>(&json).unwrap(),
            queued
        );
        assert_eq!(
            queued.stamp(),
            ProviderStamp::Jellyfin {
                source: "home".into(),
                account: "listener".into(),
            }
        );
    }
}
