//! Where file bytes live. One interface, so the store can change without
//! touching anything that uses it: local disk under the data root, or an
//! S3-compatible object store (K5.12, `object`). New uploads go to the
//! primary store (`AGENT_WORKSPACE_FILE_STORE`); each file row names the
//! store its bytes are in (`files.store_id`), and reads follow it. Keys are
//! opaque, made only of the workspace and file IDs, and never contain a
//! machine path.

use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};

use axum::body::{Body, Bytes};
use futures_util::{Stream, StreamExt};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::{config::AppConfig, error::AppError};

/// The folder under the data root that holds uploaded files.
const LOCAL_FOLDER: &str = "files";

#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)] // one per request, never in a collection
pub enum FileStore {
    Local(LocalDisk),
    Object(super::object::ObjectBucket),
}

/// The local store's id in `files.store_id`.
pub const LOCAL: &str = "local";
/// The S3-compatible store's.
pub const OBJECT: &str = "object";
/// A workspace's own bucket's id starts with this (K5.20).
pub const WORKSPACE_PREFIX: &str = "ws-";

/// Who reads what a store is asked to keep. A workspace's own bucket is
/// read with keys its managers hold, so it keeps only what the workspace
/// may read; a DM's or group's files, and archives that hold them, stay in
/// the server's store (`files.members_only` holds this in the database).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Readers {
    /// Anyone the workspace lets read it.
    Workspace,
    /// A DM's or group's members only.
    Members,
}

/// Files on this machine's disk, under `<data root>/files`.
#[derive(Clone, Debug)]
pub struct LocalDisk {
    root: PathBuf,
}

/// What a streamed write stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    pub length: u64,
    /// Lowercase hex.
    pub sha256: String,
}

/// Why a once-only write of declared bytes kept nothing.
#[derive(Debug)]
pub enum NotKept {
    /// Bytes are already under the key.
    Taken,
    /// Another request is sending the key's bytes now.
    Arriving,
    /// What arrived isn't the declared size or SHA-256 (which one).
    Mismatch(&'static str),
    Failed(AppError),
}

/// Bytes read back from the store.
pub struct StoredBytes {
    pub body: Body,
    pub length: u64,
}

/// Opens the store a row names by its id (a history payload's), for code
/// that reads rows kept in several stores: the configured store for new
/// writes, any other by id.
#[derive(Clone)]
pub struct Stores<'a> {
    pool: &'a sqlx::PgPool,
    config: &'a AppConfig,
    /// Moved payloads read before a transaction opened, by key. When set,
    /// nothing else is read from a store (`history::read_moved_payload`).
    warmed: Option<std::collections::HashMap<String, serde_json::Value>>,
}

impl<'a> Stores<'a> {
    pub fn of(state: &'a crate::AppState) -> Self {
        Self {
            pool: &state.pool,
            config: &state.config,
            warmed: None,
        }
    }

    /// Only these payloads, already read: for use inside a transaction.
    pub fn warmed(
        state: &'a crate::AppState,
        payloads: std::collections::HashMap<String, serde_json::Value>,
    ) -> Self {
        Self {
            warmed: Some(payloads),
            ..Self::of(state)
        }
    }

    pub(crate) fn warmed_payloads(
        &self,
    ) -> Option<&std::collections::HashMap<String, serde_json::Value>> {
        self.warmed.as_ref()
    }

    /// Where new payloads go.
    pub fn configured(&self) -> FileStore {
        FileStore::from_config(self.config)
    }

    /// The store `id` names.
    pub async fn open(&self, id: &str) -> Result<FileStore, AppError> {
        FileStore::resolve_with(self.pool, self.config, id).await
    }
}

impl FileStore {
    /// Where new uploads go.
    pub fn from_config(config: &AppConfig) -> Self {
        match (config.file_store.as_str(), &config.object_store) {
            (OBJECT, Some(object)) => {
                Self::Object(super::object::ObjectBucket::new(object.clone()))
            }
            _ => Self::local(config),
        }
    }

    fn local(config: &AppConfig) -> Self {
        Self::Local(LocalDisk {
            root: config.data_root.join(LOCAL_FOLDER),
        })
    }

    /// The store a file row names, a workspace's own bucket included.
    pub async fn resolve(state: &crate::AppState, id: &str) -> Result<Self, AppError> {
        Self::resolve_with(&state.pool, &state.config, id).await
    }

    /// [`Self::resolve`] for commands that have no full app state.
    pub async fn resolve_with(
        pool: &sqlx::PgPool,
        config: &AppConfig,
        id: &str,
    ) -> Result<Self, AppError> {
        if id.starts_with(WORKSPACE_PREFIX) {
            return super::workspace_store::open(pool, config, id)
                .await
                .map(Self::Object);
        }
        Self::named(config, id)
    }

    /// Where a workspace's new uploads go: its own bucket when it has one
    /// (K5.20) and the workspace may read what's kept, otherwise the
    /// server's primary store. Read on each upload, never held per
    /// workspace.
    pub async fn for_uploads(
        state: &crate::AppState,
        connection: &mut sqlx::PgConnection,
        workspace: uuid::Uuid,
        readers: Readers,
    ) -> Result<Self, AppError> {
        if readers == Readers::Members {
            return Ok(Self::from_config(&state.config));
        }
        match super::workspace_store::active(&state.config, connection, workspace).await? {
            Some(bucket) => Ok(Self::Object(bucket)),
            None => Ok(Self::from_config(&state.config)),
        }
    }

    /// One of this server's configured stores (not a workspace's own).
    pub fn named(config: &AppConfig, id: &str) -> Result<Self, AppError> {
        match (id, &config.object_store) {
            (LOCAL, _) => Ok(Self::local(config)),
            (OBJECT, Some(object)) => Ok(Self::Object(super::object::ObjectBucket::new(
                object.clone(),
            ))),
            _ => Err(AppError::Internal("a file's store isn't configured")),
        }
    }

    /// Every store this server is configured with.
    pub fn all(config: &AppConfig) -> Vec<Self> {
        let mut stores = vec![Self::local(config)];
        if let Some(object) = &config.object_store {
            stores.push(Self::Object(super::object::ObjectBucket::new(
                object.clone(),
            )));
        }
        stores
    }

    /// The store's name, kept with each file (`files.store_id`) so files
    /// can move between stores (K5.13).
    pub fn id(&self) -> &str {
        match self {
            Self::Local(_) => LOCAL,
            Self::Object(bucket) => bucket.id(),
        }
    }

    /// A link a client uploads straight to (K5.20); None for disk, which
    /// keeps the upload route through the server.
    pub fn presign_put(
        &self,
        key: &str,
        ttl: std::time::Duration,
        content_type: &str,
        length: u64,
        sha256: &[u8; 32],
    ) -> Result<Option<super::object::PutLink>, AppError> {
        valid(key)?;
        match self {
            Self::Local(_) => Ok(None),
            Self::Object(bucket) => bucket
                .presign_put(key, ttl, content_type, length, sha256)
                .map(Some),
        }
    }

    /// What is stored under a key, or None.
    pub async fn head(&self, key: &str) -> Result<Option<super::object::Head>, AppError> {
        valid(key)?;
        match self {
            Self::Local(disk) => match tokio::fs::metadata(disk.path(key)?).await {
                Ok(metadata) => Ok(Some(super::object::Head {
                    length: metadata.len(),
                    sha256: None,
                })),
                Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
                Err(_) => Err(AppError::Internal("read file store metadata")),
            },
            Self::Object(bucket) => bucket.head(key).await,
        }
    }

    /// The first `count` bytes under a key.
    pub async fn read_start(&self, key: &str, count: u64) -> Result<Vec<u8>, AppError> {
        valid(key)?;
        match self {
            Self::Local(disk) => {
                use tokio::io::AsyncReadExt;
                let file = tokio::fs::File::open(disk.path(key)?)
                    .await
                    .map_err(not_found)?;
                let mut bytes = Vec::new();
                file.take(count)
                    .read_to_end(&mut bytes)
                    .await
                    .map_err(|_| AppError::Internal("read file from the file store"))?;
                Ok(bytes)
            }
            Self::Object(bucket) => bucket.read_start(key, count).await,
        }
    }

    /// A link the store itself serves the key from, for `ttl`; None for
    /// disk, which the app serves.
    pub fn presign_get(
        &self,
        key: &str,
        ttl: std::time::Duration,
        content_type: &str,
        disposition: &str,
    ) -> Result<Option<url::Url>, AppError> {
        if !valid_key(key) {
            return Err(AppError::Internal("invalid file store key"));
        }
        match self {
            Self::Local(_) => Ok(None),
            Self::Object(bucket) => bucket
                .presign_get(key, ttl, content_type, disposition)
                .map(Some),
        }
    }

    /// Streams bytes under a key that isn't in use yet, never holding more
    /// than one chunk; past `limit` bytes it stops, keeps nothing, and
    /// answers `PayloadTooLarge`.
    pub async fn put_stream<S, E>(
        &self,
        key: &str,
        chunks: S,
        limit: u64,
    ) -> Result<Written, AppError>
    where
        S: Stream<Item = Result<Bytes, E>> + Send + Unpin,
    {
        match self {
            Self::Local(disk) => disk.put_stream(key, chunks, limit).await,
            Self::Object(bucket) => {
                valid(key)?;
                bucket.put_stream(key, chunks, limit).await
            }
        }
    }

    /// Streams bytes under `key` only when they are exactly `length` bytes
    /// with that SHA-256 (lowercase hex) and nothing is under the key yet:
    /// the bytes of an upload sent to this server's own link
    /// (`upload_link`). Anything else keeps nothing. One request at a time
    /// sends a key's bytes, so requests side by side never hold more than
    /// `length` bytes between them. Disk only: a bucket takes its uploads
    /// itself, through its own signed link.
    pub async fn put_declared<S, E>(
        &self,
        key: &str,
        chunks: S,
        length: u64,
        sha256: &str,
    ) -> Result<(), NotKept>
    where
        S: Stream<Item = Result<Bytes, E>> + Send + Unpin,
    {
        match self {
            Self::Local(disk) => disk.put_declared(key, chunks, length, sha256).await,
            Self::Object(_) => Err(NotKept::Failed(AppError::Internal(
                "a bucket takes its uploads itself",
            ))),
        }
    }

    /// Stores bytes under a key that isn't in use yet.
    pub async fn put(&self, key: &str, bytes: &[u8]) -> Result<(), AppError> {
        match self {
            Self::Local(disk) => disk.put(key, bytes).await,
            Self::Object(bucket) => {
                valid(key)?;
                bucket.put(key, bytes).await
            }
        }
    }

    pub async fn get(&self, key: &str) -> Result<StoredBytes, AppError> {
        match self {
            Self::Local(disk) => disk.get(key).await,
            Self::Object(bucket) => {
                valid(key)?;
                bucket.get(key).await
            }
        }
    }

    /// `length` bytes from `start`, which the caller has checked lie inside
    /// what is stored: one byte range of a file a browser plays in place.
    pub async fn get_range(
        &self,
        key: &str,
        start: u64,
        length: u64,
    ) -> Result<StoredBytes, AppError> {
        match self {
            Self::Local(disk) => disk.get_range(key, start, length).await,
            Self::Object(bucket) => {
                valid(key)?;
                bucket.get_range(key, start, length).await
            }
        }
    }

    pub async fn read_all(&self, key: &str, maximum: u64) -> Result<Vec<u8>, AppError> {
        match self {
            Self::Local(disk) => disk.read_all(key, maximum).await,
            Self::Object(bucket) => {
                valid(key)?;
                bucket.read_all(key, maximum).await
            }
        }
    }

    /// Deletes a key. Deleting one that is already gone succeeds.
    pub async fn delete(&self, key: &str) -> Result<(), AppError> {
        match self {
            Self::Local(disk) => disk.delete(key).await,
            Self::Object(bucket) => {
                valid(key)?;
                bucket.delete(key).await
            }
        }
    }

    /// Deletes every key of a workspace (keys start with its id, H1.24).
    /// Deleting a workspace with nothing stored succeeds.
    pub async fn delete_workspace(&self, workspace: uuid::Uuid) -> Result<(), AppError> {
        match self {
            Self::Local(disk) => {
                let folder = disk.root.join(workspace.simple().to_string());
                match tokio::fs::remove_dir_all(&folder).await {
                    Ok(()) => Ok(()),
                    Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
                    Err(_) => Err(AppError::Internal("workspace files could not be deleted")),
                }
            }
            Self::Object(bucket) => bucket
                .delete_prefix(&format!("{}/", workspace.simple()))
                .await
                .map_err(|_| AppError::Internal("workspace files could not be deleted")),
        }
    }
}

fn valid(key: &str) -> Result<(), AppError> {
    if valid_key(key) {
        Ok(())
    } else {
        Err(AppError::Internal("invalid file store key"))
    }
}

/// Keys are written by the server alone; this refuses anything that could
/// step outside the store's folder anyway.
fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 200
        && key.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || matches!(byte, b'-' | b'.' | b'a'..=b'z'))
        })
}

impl LocalDisk {
    fn path(&self, key: &str) -> Result<PathBuf, AppError> {
        if !valid_key(key) {
            return Err(AppError::Internal("invalid file store key"));
        }
        Ok(self.root.join(key))
    }

    async fn put(&self, key: &str, bytes: &[u8]) -> Result<(), AppError> {
        let path = self.path(key)?;
        let parent = path
            .parent()
            .ok_or(AppError::Internal("file store key has no folder"))?;
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|_| AppError::Internal("create file store folder"))?;
        // Write to a temporary name, then rename, so a crash never leaves a
        // half-written file under the real key.
        let partial = partial_path(&path);
        let result = async {
            let mut file = tokio::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&partial)
                .await?;
            file.write_all(bytes).await?;
            file.sync_all().await?;
            tokio::fs::rename(&partial, &path).await
        }
        .await;
        if result.is_err() {
            let _ = tokio::fs::remove_file(&partial).await;
            return Err(AppError::Internal("write file to the file store"));
        }
        Ok(())
    }

    async fn put_stream<S, E>(
        &self,
        key: &str,
        mut chunks: S,
        limit: u64,
    ) -> Result<Written, AppError>
    where
        S: Stream<Item = Result<Bytes, E>> + Send + Unpin,
    {
        let path = self.path(key)?;
        let parent = path
            .parent()
            .ok_or(AppError::Internal("file store key has no folder"))?;
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|_| AppError::Internal("create file store folder"))?;
        let partial = partial_path(&path);
        let result: Result<Written, AppError> = async {
            let mut file = tokio::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&partial)
                .await
                .map_err(|_| AppError::Internal("write file to the file store"))?;
            let mut hasher = Sha256::new();
            let mut length = 0_u64;
            while let Some(chunk) = chunks.next().await {
                let chunk = chunk.map_err(|_| AppError::Validation("body"))?;
                length = length.saturating_add(chunk.len() as u64);
                if length > limit {
                    return Err(AppError::PayloadTooLarge);
                }
                hasher.update(&chunk);
                file.write_all(&chunk)
                    .await
                    .map_err(|_| AppError::Internal("write file to the file store"))?;
            }
            file.sync_all()
                .await
                .map_err(|_| AppError::Internal("write file to the file store"))?;
            tokio::fs::rename(&partial, &path)
                .await
                .map_err(|_| AppError::Internal("write file to the file store"))?;
            Ok(Written {
                length,
                sha256: hex::encode(hasher.finalize()),
            })
        }
        .await;
        if result.is_err() {
            let _ = tokio::fs::remove_file(&partial).await;
        }
        result
    }

    async fn put_declared<S, E>(
        &self,
        key: &str,
        mut chunks: S,
        length: u64,
        sha256: &str,
    ) -> Result<(), NotKept>
    where
        S: Stream<Item = Result<Bytes, E>> + Send + Unpin,
    {
        const WRITE: AppError = AppError::Internal("write file to the file store");
        let path = self.path(key).map_err(NotKept::Failed)?;
        // Refused before any of the body is read.
        if tokio::fs::try_exists(&path).await.unwrap_or(false) {
            return Err(NotKept::Taken);
        }
        let parent = path.parent().ok_or(NotKept::Failed(AppError::Internal(
            "file store key has no folder",
        )))?;
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|_| NotKept::Failed(AppError::Internal("create file store folder")))?;
        // One request at a time holds the claim on the key's arriving
        // bytes, and writes them under a name of its own. The claim and
        // the bytes go when this request ends, however it ends.
        let (file, arriving) = claim_arriving(&path)?;
        let mut file = tokio::fs::File::from_std(file);
        // A request that kept its bytes and let go since the first look.
        if tokio::fs::try_exists(&path).await.unwrap_or(false) {
            return Err(NotKept::Taken);
        }
        let mut hasher = Sha256::new();
        let mut arrived = 0_u64;
        while let Some(chunk) = chunks.next().await {
            let chunk = chunk.map_err(|_| NotKept::Failed(AppError::Validation("body")))?;
            arrived = arrived.saturating_add(chunk.len() as u64);
            if arrived > length {
                return Err(NotKept::Mismatch("size"));
            }
            hasher.update(&chunk);
            file.write_all(&chunk)
                .await
                .map_err(|_| NotKept::Failed(WRITE))?;
        }
        if arrived != length {
            return Err(NotKept::Mismatch("size"));
        }
        if hex::encode(hasher.finalize()) != sha256 {
            return Err(NotKept::Mismatch("sha256"));
        }
        file.sync_all().await.map_err(|_| NotKept::Failed(WRITE))?;
        // A hard link never replaces what is there, and the name linked
        // from is this request's alone: what lands under the key is the
        // file checked above, whoever holds the claim by now.
        match tokio::fs::hard_link(&arriving.bytes, &path).await {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => Err(NotKept::Taken),
            // This request sat untouched so long that another took its
            // claim over and removed its bytes.
            Err(error) if error.kind() == ErrorKind::NotFound => {
                if tokio::fs::try_exists(&path).await.unwrap_or(false) {
                    Err(NotKept::Taken)
                } else {
                    Err(NotKept::Arriving)
                }
            }
            Err(_) => Err(NotKept::Failed(WRITE)),
        }
    }

    async fn get(&self, key: &str) -> Result<StoredBytes, AppError> {
        let path = self.path(key)?;
        let file = tokio::fs::File::open(&path).await.map_err(not_found)?;
        let length = file
            .metadata()
            .await
            .map_err(|_| AppError::Internal("read file store metadata"))?
            .len();
        Ok(StoredBytes {
            body: Body::from_stream(tokio_util::io::ReaderStream::new(file)),
            length,
        })
    }

    async fn get_range(&self, key: &str, start: u64, length: u64) -> Result<StoredBytes, AppError> {
        use tokio::io::{AsyncReadExt, AsyncSeekExt};
        let path = self.path(key)?;
        let mut file = tokio::fs::File::open(&path).await.map_err(not_found)?;
        file.seek(std::io::SeekFrom::Start(start))
            .await
            .map_err(|_| AppError::Internal("read file from the file store"))?;
        Ok(StoredBytes {
            body: Body::from_stream(tokio_util::io::ReaderStream::new(file.take(length))),
            length,
        })
    }

    async fn read_all(&self, key: &str, maximum: u64) -> Result<Vec<u8>, AppError> {
        let path = self.path(key)?;
        let length = tokio::fs::metadata(&path).await.map_err(not_found)?.len();
        if length > maximum {
            return Err(AppError::PayloadTooLarge);
        }
        tokio::fs::read(&path).await.map_err(not_found)
    }

    async fn delete(&self, key: &str) -> Result<(), AppError> {
        let path = self.path(key)?;
        // Bytes still arriving under the key, or left by a process that
        // died as they arrived, go with it.
        {
            let claim = arriving_path(&path);
            let _held = hold_folder(&claim);
            if let Some(holder) = claim_holder(&claim) {
                let _ = std::fs::remove_file(arriving_bytes_path(&path, &holder));
            }
            let _ = std::fs::remove_file(claim);
        }
        match tokio::fs::remove_file(&path).await {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(_) => Err(AppError::Internal("delete file from the file store")),
        }
    }
}

/// How long a key's arriving bytes may sit untouched before another request
/// takes the claim over: their request's process died, or its client did.
const ARRIVING_STALE: std::time::Duration = std::time::Duration::from_secs(120);

/// The claim on a key's arriving bytes, from this server's own upload
/// link: a file that names the one request sending them now.
fn arriving_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".arriving");
    path.with_file_name(name)
}

/// Where the request `id` writes a key's bytes as they arrive. No other
/// request writes or links this name, so a request that lost its claim
/// can't put another's bytes under the key.
fn arriving_bytes_path(path: &Path, id: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".arriving-{id}"));
    path.with_file_name(name)
}

/// The request a claim names, when it names one.
fn claim_holder(claim: &Path) -> Option<String> {
    let holder = std::fs::read_to_string(claim).ok()?;
    is_request_id(&holder).then_some(holder)
}

fn is_request_id(text: &str) -> bool {
    text.len() == 32
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Holds the folder of `file` for the few file steps that look at a claim
/// and then take it, take it over or let it go, so that no two requests, in
/// this process or another on the same disk, are between those steps at
/// once. The lock is on the folder itself: nothing is left in it, and it
/// goes when the handle closes, however its holder ends. Never held across
/// an await.
///
/// `None` where the folder can't be locked (it is gone, or the disk has no
/// locks): the steps then run as they would alone.
fn hold_folder(file: &Path) -> Option<std::fs::File> {
    let folder = std::fs::File::open(file.parent()?).ok()?;
    loop {
        match folder.lock() {
            Ok(()) => return Some(folder),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
}

/// Makes the claim file naming the request `id`, only if no claim is
/// there.
fn take_claim(claim: &Path, id: &str) -> std::io::Result<()> {
    use std::io::Write;

    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(claim)?;
    if let Err(error) = file.write_all(id.as_bytes()) {
        let _ = std::fs::remove_file(claim);
        return Err(error);
    }
    Ok(())
}

/// Takes the claim on a key's arriving bytes for one request, and makes
/// the file its bytes arrive in. The folder is held from the first look at
/// the claim until both are made: of two requests that find the same claim
/// left untouched, one takes it over and the other finds the first's. And
/// bytes under a request's name are there only while the claim names that
/// request, so whoever deletes the key or takes the claim over finds them.
fn claim_arriving(path: &Path) -> Result<(std::fs::File, Arriving), NotKept> {
    let failed = |_| NotKept::Failed(AppError::Internal("write file to the file store"));
    let claim = arriving_path(path);
    let id = uuid::Uuid::now_v7().simple().to_string();
    let held = hold_folder(path);
    match take_claim(&claim, &id) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            // Held: by a request whose bytes are still arriving, or left
            // by one that never let go.
            let held_bytes = claim_holder(&claim).map(|holder| arriving_bytes_path(path, &holder));
            let touched = |file: &Path| {
                std::fs::metadata(file)
                    .and_then(|metadata| metadata.modified())
                    .ok()
            };
            let last = held_bytes
                .as_deref()
                .and_then(touched)
                .or_else(|| touched(&claim));
            let untouched = last.and_then(|last| last.elapsed().ok());
            if untouched.is_none_or(|age| age < ARRIVING_STALE) {
                return Err(NotKept::Arriving);
            }
            // Taken over. If that request is alive after all, its bytes
            // have lost their name and it can keep nothing.
            if let Some(bytes) = &held_bytes {
                let _ = std::fs::remove_file(bytes);
            }
            let _ = std::fs::remove_file(&claim);
            match take_claim(&claim, &id) {
                Ok(()) => {}
                // Only where the folder couldn't be held.
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                    return Err(NotKept::Arriving);
                }
                Err(error) => return Err(failed(error)),
            }
        }
        Err(error) => return Err(failed(error)),
    }
    let arriving = Arriving {
        bytes: arriving_bytes_path(path, &id),
        claim,
        id,
    };
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&arriving.bytes);
    // Let go before `arriving` can be dropped: letting a claim go holds
    // the folder too.
    drop(held);
    Ok((file.map_err(failed)?, arriving))
}

/// One request's hold on a key's arriving bytes. Dropping it removes the
/// request's bytes, and the claim while it still names this request, so
/// both go even when the request is dropped mid-way (its client went
/// away), and a request that lost its claim leaves its successor's alone.
struct Arriving {
    claim: PathBuf,
    bytes: PathBuf,
    id: String,
}

impl Drop for Arriving {
    fn drop(&mut self) {
        // Held from the look at the claim to its removal, so the claim
        // removed is the one looked at.
        let _held = hold_folder(&self.claim);
        let _ = std::fs::remove_file(&self.bytes);
        if std::fs::read_to_string(&self.claim).is_ok_and(|holder| holder == self.id) {
            let _ = std::fs::remove_file(&self.claim);
        }
    }
}

fn partial_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".partial-{}", uuid::Uuid::now_v7().simple()));
    path.with_file_name(name)
}

fn not_found(error: std::io::Error) -> AppError {
    if error.kind() == ErrorKind::NotFound {
        AppError::NotFound("file")
    } else {
        AppError::Internal("read file from the file store")
    }
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    #[test]
    fn keys_cannot_leave_the_store() {
        assert!(valid_key("0192/0192aa-bb/original"));
        assert!(valid_key("ab/cd.thumb"));
        assert!(!valid_key("../etc/passwd"));
        assert!(!valid_key("a//b"));
        assert!(!valid_key("/abs"));
        assert!(!valid_key("a/./b"));
        assert!(!valid_key("A/B"));
    }

    #[tokio::test]
    async fn local_disk_round_trips_and_deletes() {
        let root = TempDir::new().expect("root");
        let store = FileStore::Local(LocalDisk {
            root: root.path().to_path_buf(),
        });
        store.put("aa/bb", b"hello").await.expect("put");
        assert_eq!(store.read_all("aa/bb", 10).await.expect("read"), b"hello");
        assert!(matches!(
            store.read_all("aa/bb", 2).await,
            Err(AppError::PayloadTooLarge)
        ));
        store.delete("aa/bb").await.expect("delete");
        store.delete("aa/bb").await.expect("delete twice");
        // Streamed: kept whole within the limit, nothing kept past it.
        let chunks = || {
            futures_util::stream::iter(
                ["hel", "lo"].map(|piece| Ok::<_, std::io::Error>(Bytes::from(piece))),
            )
        };
        let written = store
            .put_stream("aa/cc", chunks(), 5)
            .await
            .expect("stream");
        assert_eq!(written.length, 5);
        assert_eq!(written.sha256, hex::encode(Sha256::digest(b"hello")));
        assert_eq!(store.read_all("aa/cc", 10).await.expect("read"), b"hello");
        assert!(matches!(
            store.put_stream("aa/dd", chunks(), 4).await,
            Err(AppError::PayloadTooLarge)
        ));
        assert!(matches!(
            store.read_all("aa/dd", 10).await,
            Err(AppError::NotFound(_))
        ));
        let folder = std::fs::read_dir(root.path().join("aa")).expect("folder");
        assert_eq!(folder.count(), 1, "no partial file is left behind");
        assert!(matches!(
            store.read_all("aa/bb", 10).await,
            Err(AppError::NotFound(_))
        ));
    }

    /// An upload's bytes are kept only when they are the ones declared,
    /// and only once.
    #[tokio::test]
    async fn declared_bytes_are_kept_once_and_only_as_declared() {
        let root = TempDir::new().expect("root");
        let store = FileStore::Local(LocalDisk {
            root: root.path().to_path_buf(),
        });
        let chunks = |pieces: &'static [&'static str]| {
            futures_util::stream::iter(
                pieces
                    .iter()
                    .map(|piece| Ok::<_, std::io::Error>(Bytes::from(*piece))),
            )
        };
        let hello = hex::encode(Sha256::digest(b"hello"));
        for (pieces, length, refused) in [
            (&["hel"][..], 5, "size"),
            (&["hel", "lo!"][..], 5, "size"),
            (&["jello"][..], 5, "sha256"),
        ] {
            let kept = store
                .put_declared("aa/ee", chunks(pieces), length, &hello)
                .await;
            assert!(
                matches!(kept, Err(NotKept::Mismatch(field)) if field == refused),
                "{pieces:?}: {kept:?}"
            );
            assert!(matches!(
                store.read_all("aa/ee", 10).await,
                Err(AppError::NotFound(_))
            ));
        }
        store
            .put_declared("aa/ee", chunks(&["hel", "lo"]), 5, &hello)
            .await
            .expect("kept");
        assert_eq!(store.read_all("aa/ee", 10).await.expect("read"), b"hello");
        assert!(matches!(
            store
                .put_declared("aa/ee", chunks(&["hello"]), 5, &hello)
                .await,
            Err(NotKept::Taken)
        ));
        let folder = std::fs::read_dir(root.path().join("aa")).expect("folder");
        assert_eq!(folder.count(), 1, "no partial file is left behind");
    }

    /// One request at a time sends a key's bytes; a request dropped mid-way
    /// leaves nothing, and one whose process died is taken over once its
    /// bytes have sat untouched.
    #[tokio::test]
    async fn one_request_at_a_time_sends_a_keys_bytes() {
        use std::time::{Duration, SystemTime};

        let root = TempDir::new().expect("root");
        let store = FileStore::Local(LocalDisk {
            root: root.path().to_path_buf(),
        });
        let hello = hex::encode(Sha256::digest(b"hello"));
        let whole =
            || futures_util::stream::iter([Ok::<_, std::io::Error>(Bytes::from_static(b"hello"))]);
        // The first request has sent three bytes and its client has stalled.
        let stalled =
            futures_util::stream::iter([Ok::<_, std::io::Error>(Bytes::from_static(b"hel"))])
                .chain(futures_util::stream::pending());
        let mut first = Box::pin(store.put_declared("aa/ff", stalled, 5, &hello));
        assert!(
            tokio::time::timeout(Duration::from_millis(300), &mut first)
                .await
                .is_err(),
            "still arriving"
        );
        let folder = root.path().join("aa");
        let files = || std::fs::read_dir(&folder).expect("folder").count();
        let arriving = folder.join("ff.arriving");
        assert!(arriving.exists());
        assert_eq!(files(), 2, "the claim and the request's bytes");
        assert!(matches!(
            store.put_declared("aa/ff", whole(), 5, &hello).await,
            Err(NotKept::Arriving)
        ));
        assert_eq!(files(), 2, "a refused request leaves the claim");
        // Its client gone, the request is dropped, and its bytes with it.
        drop(first);
        assert_eq!(files(), 0);

        // A claim left by a process that died: held while fresh, taken over
        // once untouched for long enough.
        let age = |file: &Path| {
            std::fs::File::options()
                .write(true)
                .open(file)
                .expect("open")
                .set_modified(SystemTime::now() - ARRIVING_STALE - Duration::from_secs(1))
                .expect("age");
        };
        let dead = "0".repeat(32);
        let left = folder.join(format!("ff.arriving-{dead}"));
        std::fs::write(&arriving, &dead).expect("claim left behind");
        std::fs::write(&left, b"he").expect("bytes left behind");
        age(&arriving);
        assert!(matches!(
            store.put_declared("aa/ff", whole(), 5, &hello).await,
            Err(NotKept::Arriving)
        ));
        age(&left);
        store
            .put_declared("aa/ff", whole(), 5, &hello)
            .await
            .expect("taken over");
        assert_eq!(store.read_all("aa/ff", 10).await.expect("read"), b"hello");
        assert_eq!(files(), 1);

        // Deleting a key takes bytes still arriving under it too.
        std::fs::write(&arriving, &dead).expect("claim left behind");
        std::fs::write(&left, b"he").expect("bytes left behind");
        store.delete("aa/ff").await.expect("delete");
        assert_eq!(files(), 0);
    }

    /// A request that stalled until another took its claim over is still
    /// alive: when it goes on, it keeps nothing, and neither removes nor
    /// publishes what its successor is sending.
    #[tokio::test]
    async fn a_request_that_lost_its_claim_keeps_nothing() {
        use std::time::{Duration, SystemTime};

        use futures_util::stream;

        let root = TempDir::new().expect("root");
        let store = FileStore::Local(LocalDisk {
            root: root.path().to_path_buf(),
        });
        let folder = root.path().join("aa");
        let names = || {
            let mut names = std::fs::read_dir(&folder)
                .expect("folder")
                .map(|entry| {
                    entry
                        .expect("entry")
                        .file_name()
                        .into_string()
                        .expect("name")
                })
                .collect::<Vec<_>>();
            names.sort();
            names
        };
        let hello = hex::encode(Sha256::digest(b"hello"));
        let piece = |bytes: &'static [u8]| Ok::<_, std::io::Error>(Bytes::from_static(bytes));
        let wait = Duration::from_millis(300);
        // The first request sends three bytes, stalls, and goes on only
        // when told to.
        let (go_on, told) = tokio::sync::oneshot::channel::<()>();
        let rest = stream::once(async move {
            let _ = told.await;
            piece(b"lo")
        });
        let stalled = Box::pin(stream::iter([piece(b"hel")]).chain(rest));
        let mut first = Box::pin(store.put_declared("aa/gg", stalled, 5, &hello));
        assert!(tokio::time::timeout(wait, &mut first).await.is_err());
        let held = names();
        assert_eq!(held.len(), 2, "{held:?}");
        let first_bytes = folder.join(&held[1]);
        std::fs::File::options()
            .write(true)
            .open(&first_bytes)
            .expect("open")
            .set_modified(SystemTime::now() - ARRIVING_STALE - Duration::from_secs(1))
            .expect("age");
        // A retry takes the claim over; it has sent other bytes of the
        // same size so far, and none of them are checked yet.
        let other = stream::iter([piece(b"jel")]).chain(stream::pending());
        let mut second = Box::pin(store.put_declared("aa/gg", other, 5, &hello));
        assert!(tokio::time::timeout(wait, &mut second).await.is_err());
        let taken_over = names();
        assert_eq!(taken_over.len(), 2, "{taken_over:?}");
        assert!(
            !first_bytes.exists(),
            "the first request's bytes lost their name"
        );
        // The first request goes on and ends: its bytes were the declared
        // ones, and still nothing is under the key, because the claim is
        // no longer its own. Its successor's claim and bytes stay.
        go_on.send(()).expect("go on");
        let ended = tokio::time::timeout(Duration::from_secs(5), &mut first)
            .await
            .expect("ended");
        assert!(matches!(ended, Err(NotKept::Arriving)), "{ended:?}");
        assert!(matches!(
            store.read_all("aa/gg", 10).await,
            Err(AppError::NotFound(_))
        ));
        assert_eq!(names(), taken_over);
        // The retry's client goes away, and a whole upload is then kept.
        drop(second);
        assert!(names().is_empty());
        store
            .put_declared("aa/gg", stream::iter([piece(b"hello")]), 5, &hello)
            .await
            .expect("kept");
        assert_eq!(store.read_all("aa/gg", 10).await.expect("read"), b"hello");
        assert_eq!(names(), ["gg"]);
    }

    /// Retries that find the same claim left untouched, at the same moment:
    /// one takes it over, and the others find that one's claim. Without the
    /// hold on the folder each could remove the claim another had just
    /// taken, so several sent their bytes at once, and a displaced one's
    /// bytes were left where deleting the key can't find them.
    #[test]
    fn one_retry_takes_over_a_claim_left_untouched() {
        use std::time::{Duration, SystemTime};

        const RETRIES: usize = 8;
        let root = TempDir::new().expect("root");
        let folder = root.path().join("aa");
        std::fs::create_dir_all(&folder).expect("folder");
        let path = folder.join("hh");
        let claim = arriving_path(&path);
        let dead = "0".repeat(32);
        let left = arriving_bytes_path(&path, &dead);
        for round in 0..200 {
            std::fs::write(&claim, &dead).expect("claim left behind");
            std::fs::write(&left, b"he").expect("bytes left behind");
            for file in [&claim, &left] {
                std::fs::File::options()
                    .write(true)
                    .open(file)
                    .expect("open")
                    .set_modified(SystemTime::now() - ARRIVING_STALE - Duration::from_secs(1))
                    .expect("age");
            }
            let together = std::sync::Barrier::new(RETRIES);
            let claims = std::thread::scope(|scope| {
                let retries = (0..RETRIES)
                    .map(|_| {
                        scope.spawn(|| {
                            together.wait();
                            claim_arriving(&path)
                        })
                    })
                    .collect::<Vec<_>>();
                retries
                    .into_iter()
                    .map(|retry| retry.join().expect("retry"))
                    .collect::<Vec<_>>()
            });
            let sending = claims
                .iter()
                .filter_map(|claim| claim.as_ref().ok())
                .map(|(_, arriving)| arriving.id.clone())
                .collect::<Vec<_>>();
            assert_eq!(sending.len(), 1, "round {round}: one retry sends");
            assert!(
                claims
                    .iter()
                    .all(|claim| matches!(claim, Ok(_) | Err(NotKept::Arriving))),
                "round {round}: the others are told bytes are arriving"
            );
            let mut names = std::fs::read_dir(&folder)
                .expect("folder")
                .map(|entry| {
                    entry
                        .expect("entry")
                        .file_name()
                        .into_string()
                        .expect("name")
                })
                .collect::<Vec<_>>();
            names.sort();
            assert_eq!(
                names,
                [
                    "hh.arriving".to_owned(),
                    format!("hh.arriving-{}", sending[0])
                ],
                "round {round}: the claim and its holder's bytes, nothing else"
            );
            assert_eq!(claim_holder(&claim).as_deref(), Some(sending[0].as_str()));
            drop(claims);
            assert_eq!(std::fs::read_dir(&folder).expect("folder").count(), 0);
        }
    }
}
