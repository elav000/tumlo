//! Explicit Jellyfin downloads are durable files, separate from stream ranges.
use std::fs::File;
use std::path::PathBuf;
use std::time::Duration;

use sha1::{Digest, Sha1};
use tokio::io::AsyncWriteExt;

use super::browser::{Source, View};
use super::catalog::Query;
use super::{Client, Item, Token};
use crate::media::decode::AudioDecoder;
use crate::paths::AppDirs;

const TRACK_LIMIT: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Original,
    Mp3,
}

#[derive(Clone, Debug)]
pub enum Selection {
    Track(Box<Item>),
    Collection(View),
}

#[derive(Clone, Debug)]
pub enum Operation {
    Save {
        selection: Selection,
        format: Format,
    },
    Remove(String),
    RemoveAll,
    RemoveAlbum {
        id: String,
        visible_tracks: Vec<String>,
    },
    List,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Collection {
    pub key: String,
    pub name: String,
    pub items: Vec<String>,
}

pub fn collections(dirs: &AppDirs, source: &Source, available: &[Item]) -> Vec<Collection> {
    let Ok(files) = std::fs::read_dir(directory(dirs, source)) else {
        return Vec::new();
    };
    let available: std::collections::HashSet<&str> =
        available.iter().map(|item| item.id.as_str()).collect();
    let mut collections: Vec<Collection> = files
        .flatten()
        .filter_map(|file| {
            let path = file.path();
            if path.extension()?.to_str()? != "collection" {
                return None;
            }
            let mut collection: Collection =
                serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
            collection
                .items
                .retain(|item| available.contains(item.as_str()));
            (!collection.items.is_empty()).then_some(collection)
        })
        .collect();
    collections.sort_by(|a, b| (&a.name, &a.key).cmp(&(&b.name, &b.key)));
    collections
}

pub async fn save_collection(
    dirs: &AppDirs,
    source: &Source,
    view: &View,
    items: &[Item],
) -> Result<(), String> {
    let (key, name) = match view {
        View::Tracks { album_id, name, .. } => (format!("album:{album_id}"), name),
        View::Catalog {
            query: Query::PlaylistSongs { playlist },
            name,
        } => (format!("playlist:{playlist}"), name),
        _ => return Ok(()),
    };
    if items.is_empty() {
        return Ok(());
    }
    let path = collection_path(dirs, source, &key);
    let collection = Collection {
        key,
        name: name.clone(),
        items: items.iter().map(|item| item.id.clone()).collect(),
    };
    write_record(path, &collection).await
}

const ACCOUNT_LIMIT: u64 = 10 * 1024 * 1024 * 1024;

fn directory(dirs: &AppDirs, source: &Source) -> PathBuf {
    let identity = serde_json::to_vec(&(
        &source.id,
        &source.server_id,
        &source.user_id,
        &source.server_url,
    ))
    .expect("download identity consists of strings");
    dirs.state
        .join("jellyfin-downloads")
        .join(format!("{:x}", Sha1::digest(identity)))
}

fn record_path(dirs: &AppDirs, source: &Source, item: &str) -> PathBuf {
    directory(dirs, source).join(format!("{:x}.json", Sha1::digest(item)))
}

fn path(dirs: &AppDirs, source: &Source, item: &str, format: Format) -> PathBuf {
    let suffix = match format {
        Format::Original => "original",
        Format::Mp3 => "mp3",
    };
    record_path(dirs, source, item).with_extension(suffix)
}

pub fn list(dirs: &AppDirs, source: &Source) -> Vec<Item> {
    let Ok(files) = std::fs::read_dir(directory(dirs, source)) else {
        return Vec::new();
    };
    let mut items: Vec<Item> = files
        .flatten()
        .filter_map(|file| {
            let path = file.path();
            if path.extension()?.to_str()? != "json" {
                return None;
            }
            let item: Item = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
            [Format::Original, Format::Mp3]
                .into_iter()
                .any(|format| self::path(dirs, source, &item.id, format).is_file())
                .then_some(item)
        })
        .collect();
    items.sort_by(|a, b| {
        (
            &a.album,
            a.parent_index_number,
            a.index_number,
            &a.name,
            &a.id,
        )
            .cmp(&(
                &b.album,
                b.parent_index_number,
                b.index_number,
                &b.name,
                &b.id,
            ))
    });
    items
}

pub fn remove(dirs: &AppDirs, source: &Source, item: &str) -> Result<(), String> {
    for file in [
        path(dirs, source, item, Format::Original),
        path(dirs, source, item, Format::Mp3),
        record_path(dirs, source, item),
    ] {
        match std::fs::remove_file(file) {
            Ok(()) => (),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => return Err("Could not remove the Jellyfin download.".into()),
        }
    }
    Ok(())
}

fn collection_path(dirs: &AppDirs, source: &Source, key: &str) -> PathBuf {
    directory(dirs, source).join(format!("{:x}.collection", Sha1::digest(key)))
}

pub fn album_downloads<'a>(
    album: &'a str,
    visible_tracks: &'a [String],
    available: &'a [Item],
    collections: &'a [Collection],
) -> impl Iterator<Item = &'a str> + 'a {
    let key = format!("album:{album}");
    let known_tracks: std::collections::HashSet<&str> = collections
        .iter()
        .filter(|collection| collection.key == key)
        .flat_map(|collection| &collection.items)
        .chain(visible_tracks)
        .map(String::as_str)
        .collect();
    available
        .iter()
        .filter(move |item| {
            item.album_id.as_deref() == Some(album) || known_tracks.contains(item.id.as_str())
        })
        .map(|item| item.id.as_str())
}

pub fn remove_all(dirs: &AppDirs, source: &Source) -> Result<(), String> {
    match std::fs::remove_dir_all(directory(dirs, source)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("Could not remove all Jellyfin downloads.".into()),
    }
}

pub fn remove_album(
    dirs: &AppDirs,
    source: &Source,
    album: &str,
    visible_tracks: &[String],
) -> Result<(), String> {
    let available = list(dirs, source);
    let collections = collections(dirs, source, &available);
    for track in album_downloads(album, visible_tracks, &available, &collections) {
        remove(dirs, source, track)?;
    }
    match std::fs::remove_file(collection_path(dirs, source, &format!("album:{album}"))) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("Could not remove the Jellyfin album download details.".into()),
    }
}

pub async fn selection_items(
    source: &Source,
    selection: Selection,
    client: &Client,
    token: &Token,
) -> Result<Vec<Item>, String> {
    let view = match selection {
        Selection::Track(item) => return Ok(vec![*item]),
        Selection::Collection(view) => view,
    };
    let mut items = Vec::new();
    loop {
        let start = items.len() as u32;
        let page = match &view {
            View::Tracks { album_id, .. } => {
                client
                    .album_tracks(&source.user_id, album_id, start, token)
                    .await
            }
            View::Catalog {
                query: query @ Query::PlaylistSongs { .. },
                ..
            } => client.query(&source.user_id, query, start, token).await,
            _ => {
                return Err(
                    "Only Jellyfin albums and playlists can be downloaded as collections.".into(),
                );
            }
        }
        .map_err(|error| error.to_string())?;
        if page.start_index != start || (page.items.is_empty() && start < page.total_record_count) {
            return Err("Jellyfin returned an incomplete collection.".into());
        }
        let total = page.total_record_count;
        items.extend(page.items);
        if items.len() > 10000 {
            return Err("This collection exceeds the Jellyfin download limit.".into());
        }
        if items.len() as u32 >= total {
            return Ok(items);
        }
    }
}

async fn save_record(dirs: &AppDirs, source: &Source, item: &Item) -> Result<(), String> {
    let record = record_path(dirs, source, &item.id);
    if tokio::fs::try_exists(&record).await.unwrap_or(false) {
        return Ok(());
    }
    write_record(record, item).await
}

async fn write_record(path: PathBuf, value: &impl serde::Serialize) -> Result<(), String> {
    let temporary = path.with_extension("part");
    let bytes =
        serde_json::to_vec(value).map_err(|_| "Could not encode Jellyfin download details.")?;
    if tokio::fs::write(&temporary, bytes).await.is_err()
        || tokio::fs::rename(&temporary, &path).await.is_err()
    {
        let _ = tokio::fs::remove_file(temporary).await;
        return Err("Could not save Jellyfin download details.".into());
    }
    Ok(())
}

pub struct LocalAudio {
    pub decoder: AudioDecoder,
    pub size: u64,
    pub format: Format,
}

pub fn open(dirs: &AppDirs, source: &Source, item: &str) -> Option<LocalAudio> {
    [Format::Original, Format::Mp3]
        .into_iter()
        .find_map(|format| {
            let file = File::open(path(dirs, source, item, format)).ok()?;
            let size = file.metadata().ok()?.len();
            let decoder = AudioDecoder::open(Box::new(file)).ok()?;
            Some(LocalAudio {
                decoder,
                size,
                format,
            })
        })
}

pub async fn clear_partial(dirs: &AppDirs, source: &Source) {
    let Ok(mut entries) = tokio::fs::read_dir(directory(dirs, source)).await else {
        return;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        if entry
            .path()
            .extension()
            .is_some_and(|extension| extension == "part")
        {
            let _ = tokio::fs::remove_file(entry.path()).await;
        }
    }
}

pub async fn save(
    dirs: &AppDirs,
    source: &Source,
    item: &Item,
    format: Format,
    client: &Client,
    token: &Token,
) -> Result<(), String> {
    let directory = directory(dirs, source);
    let destination = path(dirs, source, &item.id, format);
    if tokio::fs::try_exists(&destination).await.unwrap_or(false) {
        return save_record(dirs, source, item).await;
    }
    let mut response = client.download(&item.id, token, format).await?;
    let length = response.content_length();
    if length.is_some_and(|size| size == 0 || size > TRACK_LIMIT) {
        return Err("The Jellyfin download exceeds the supported track size or is empty.".into());
    }
    let part = destination.with_extension(match format {
        Format::Original => "original.part",
        Format::Mp3 => "mp3.part",
    });
    tokio::fs::create_dir_all(&directory)
        .await
        .map_err(|_| "Could not create the Jellyfin downloads directory.")?;
    let mut used = 0u64;
    let mut entries = tokio::fs::read_dir(&directory)
        .await
        .map_err(|_| "Could not measure Jellyfin download storage.")?;
    while let Some(entry) = entries
        .next_entry()
        .await
        .map_err(|_| "Could not measure Jellyfin download storage.")?
    {
        if matches!(
            entry
                .path()
                .extension()
                .and_then(|extension| extension.to_str()),
            Some("original" | "mp3")
        ) {
            used = used.saturating_add(
                entry
                    .metadata()
                    .await
                    .map_err(|_| "Could not measure Jellyfin download storage.")?
                    .len(),
            );
        } else if entry
            .path()
            .extension()
            .is_some_and(|extension| extension == "part")
        {
            let _ = tokio::fs::remove_file(entry.path()).await;
        }
    }
    let remaining = ACCOUNT_LIMIT.saturating_sub(used);
    if remaining == 0 || length.is_some_and(|length| length > remaining) {
        return Err("This Jellyfin account has reached its download storage limit.".into());
    }
    let transfer = async {
        let mut file = tokio::fs::File::create(&part)
            .await
            .map_err(|_| "Could not create the download file.")?;
        let mut size = 0;
        while let Some(chunk) = tokio::time::timeout(Duration::from_secs(30), response.chunk())
            .await
            .map_err(|_| "The Jellyfin download timed out.")?
            .map_err(|_| "The Jellyfin download was interrupted.")?
        {
            size += chunk.len() as u64;
            if size > remaining {
                return Err("This Jellyfin account has reached its download storage limit.");
            }
            if size > TRACK_LIMIT {
                return Err("The Jellyfin download exceeds the supported track size.");
            }
            file.write_all(&chunk)
                .await
                .map_err(|_| "Could not write the download file.")?;
        }
        if size == 0 || length.is_some_and(|length| length != size) {
            return Err("Jellyfin returned an incomplete download.");
        }
        file.sync_all()
            .await
            .map_err(|_| "Could not save the download file.")?;
        drop(file);
        let probe_path = part.clone();
        tokio::task::spawn_blocking(move || {
            let file = File::open(probe_path).map_err(|_| "Could not read the download.")?;
            let decoder = AudioDecoder::open(Box::new(file))
                .map_err(|_| "Tumlo cannot play this download. Try the MP3 option.")?;
            if format == Format::Mp3 && !decoder.approximate_seeks() {
                return Err("Jellyfin returned audio in a format other than MP3.");
            }
            Ok(())
        })
        .await
        .map_err(|_| "Could not validate the download file.")??;
        save_record(dirs, source, item)
            .await
            .map_err(|_| "Could not save Jellyfin track details.")?;
        tokio::fs::rename(&part, &destination)
            .await
            .map_err(|_| "Could not finish saving the download file.")
    }
    .await;
    if transfer.is_err() {
        let _ = tokio::fs::remove_file(part).await;
    }
    transfer.map_err(str::to_owned)
}
