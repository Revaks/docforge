use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use docforge_core::DocumentSpec;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{broadcast, Mutex, RwLock};

const TOKEN_BYTES: usize = 32;
const JOB_EVENT_CAPACITY: usize = 32;

/// A saved document together with its source and editor metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentRecord {
    /// Stable, random document identifier.
    pub id: String,
    /// Original upload name.
    pub name: String,
    /// Source kind: `pdf`, `docx`, `image`, or `digitized`.
    pub kind: String,
    /// Editable document title.
    pub title: String,
    /// BCP-47 language stored in the document model.
    pub language: String,
    /// Creation time in Unix milliseconds.
    pub created_at: u64,
    /// Last modification time in Unix milliseconds.
    pub updated_at: u64,
    /// Page count derived from the document model.
    pub page_count: usize,
    /// Number of text blocks in the document model.
    pub block_count: usize,
    /// Source upload identifier, when one exists.
    pub source_upload_id: Option<String>,
    /// The canonical editable document representation.
    pub spec: DocumentSpec,
}

/// Persisted upload metadata. The file path is reconstructed from its ID and
/// validated extension rather than accepting an arbitrary path from a request.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UploadRecord {
    pub id: String,
    pub name: String,
    pub extension: String,
    pub size: u64,
    pub created_at: u64,
    pub document_id: Option<String>,
}

/// A downloadable file produced by a background job.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobFile {
    pub name: String,
    pub url: String,
    pub size: u64,
    pub content_type: String,
}

/// Persisted asynchronous job state exposed by the API and SSE endpoint.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobRecord {
    pub id: String,
    pub kind: String,
    pub status: String,
    pub stage: String,
    pub progress: u8,
    pub done: Option<u64>,
    pub total: Option<u64>,
    pub created_at: u64,
    pub updated_at: u64,
    pub input: Value,
    pub output: Option<Value>,
    pub files: Vec<JobFile>,
    pub error: Option<String>,
}

/// Immutable snapshot saved before an editor update.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RevisionRecord {
    pub id: String,
    pub document_id: String,
    pub created_at: u64,
    pub note: String,
    pub edits_count: usize,
    pub snapshot: DocumentRecord,
}

/// Per-installation defaults stored in the data directory.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub default_language: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            default_language: "ru,en".to_string(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct DataStore {
    root: PathBuf,
}

impl DataStore {
    pub(crate) fn new(path: impl AsRef<Path>) -> io::Result<Self> {
        fs::create_dir_all(path.as_ref())?;
        let root = fs::canonicalize(path.as_ref())?;
        for directory in [
            "uploads",
            "documents",
            "jobs",
            "revisions",
            "figures",
            "scans",
        ] {
            fs::create_dir_all(root.join(directory))?;
        }
        Ok(Self { root })
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    fn path(&self, components: &[&str]) -> io::Result<PathBuf> {
        let mut path = self.root.clone();
        for component in components {
            if component.is_empty()
                || *component == "."
                || *component == ".."
                || Path::new(component).components().count() != 1
                || !matches!(
                    Path::new(component).components().next(),
                    Some(Component::Normal(_))
                )
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "unsafe data-directory path component",
                ));
            }
            path.push(component);
            match fs::symlink_metadata(&path) {
                Ok(metadata) if metadata.file_type().is_symlink() => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "symbolic links are not allowed inside the data directory",
                    ));
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        if !path.starts_with(&self.root) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "path escapes the data directory",
            ));
        }
        Ok(path)
    }

    pub(crate) fn upload_dir(&self, id: &str) -> io::Result<PathBuf> {
        validate_id(id)?;
        self.path(&["uploads", id])
    }

    pub(crate) fn upload_file(&self, upload: &UploadRecord) -> io::Result<PathBuf> {
        validate_id(&upload.id)?;
        if !matches!(
            upload.extension.as_str(),
            "pdf" | "docx" | "png" | "jpg" | "jpeg" | "tif" | "tiff" | "bmp" | "webp"
        ) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "unsupported stored upload extension",
            ));
        }
        self.path(&[
            "uploads",
            &upload.id,
            &format!("source.{}", upload.extension),
        ])
    }

    pub(crate) fn upload_meta(&self, id: &str) -> io::Result<PathBuf> {
        validate_id(id)?;
        self.path(&["uploads", id, "upload.json"])
    }

    pub(crate) fn document_file(&self, id: &str) -> io::Result<PathBuf> {
        validate_id(id)?;
        self.path(&["documents", &format!("{id}.json")])
    }

    pub(crate) fn corrected_page_file(
        &self,
        document_id: &str,
        asset_id: &str,
    ) -> io::Result<PathBuf> {
        validate_id(document_id)?;
        validate_id(asset_id)?;
        self.path(&["scans", document_id, &format!("{asset_id}.png")])
    }

    pub(crate) fn figure_file(&self, document_id: &str, figure_id: &str) -> io::Result<PathBuf> {
        validate_id(document_id)?;
        validate_id(figure_id)?;
        self.path(&["figures", document_id, &format!("{figure_id}.png")])
    }

    pub(crate) fn job_dir(&self, id: &str) -> io::Result<PathBuf> {
        validate_id(id)?;
        self.path(&["jobs", id])
    }

    pub(crate) fn job_file(&self, id: &str) -> io::Result<PathBuf> {
        validate_id(id)?;
        self.path(&["jobs", id, "job.json"])
    }

    pub(crate) fn job_output_file(&self, id: &str, file_name: &str) -> io::Result<PathBuf> {
        validate_id(id)?;
        validate_safe_filename(file_name)?;
        self.path(&["jobs", id, "files", file_name])
    }

    pub(crate) fn revision_file(
        &self,
        document_id: &str,
        revision_id: &str,
    ) -> io::Result<PathBuf> {
        validate_id(document_id)?;
        validate_id(revision_id)?;
        self.path(&["revisions", document_id, &format!("{revision_id}.json")])
    }

    fn token_file(&self) -> PathBuf {
        self.root.join("token")
    }

    fn settings_file(&self) -> PathBuf {
        self.root.join("settings.json")
    }

    pub(crate) fn load_documents(&self) -> io::Result<HashMap<String, DocumentRecord>> {
        let mut documents = HashMap::new();
        for entry in fs::read_dir(self.root.join("documents"))? {
            let entry = entry?;
            if !entry.file_type()?.is_file()
                || entry.path().extension().and_then(|value| value.to_str()) != Some("json")
            {
                continue;
            }
            let path = entry.path();
            let Some(id) = path.file_stem().and_then(|value| value.to_str()) else {
                continue;
            };
            if !is_valid_id(id) {
                continue;
            }
            let document: DocumentRecord = read_json(&path)?;
            if document.id == id {
                documents.insert(id.to_string(), document);
            }
        }
        Ok(documents)
    }

    pub(crate) fn load_uploads(&self) -> io::Result<HashMap<String, UploadRecord>> {
        let mut uploads = HashMap::new();
        for entry in fs::read_dir(self.root.join("uploads"))? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let Some(id) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !is_valid_id(&id) {
                continue;
            }
            let path = self.upload_meta(&id)?;
            if is_regular_file(&path)? {
                let record: UploadRecord = read_json(&path)?;
                if record.id == id {
                    uploads.insert(id, record);
                }
            }
        }
        Ok(uploads)
    }

    pub(crate) fn load_jobs(&self) -> io::Result<HashMap<String, JobRecord>> {
        let mut jobs = HashMap::new();
        for entry in fs::read_dir(self.root.join("jobs"))? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let Some(id) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !is_valid_id(&id) {
                continue;
            }
            let path = self.job_file(&id)?;
            if is_regular_file(&path)? {
                let record: JobRecord = read_json(&path)?;
                if record.id == id {
                    jobs.insert(id, record);
                }
            }
        }
        Ok(jobs)
    }

    pub(crate) fn load_revisions(&self) -> io::Result<HashMap<String, Vec<RevisionRecord>>> {
        let mut revisions: HashMap<String, Vec<RevisionRecord>> = HashMap::new();
        for entry in fs::read_dir(self.root.join("revisions"))? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let Some(document_id) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !is_valid_id(&document_id) {
                continue;
            }
            for revision_entry in fs::read_dir(entry.path())? {
                let revision_entry = revision_entry?;
                if !revision_entry.file_type()?.is_file()
                    || revision_entry
                        .path()
                        .extension()
                        .and_then(|value| value.to_str())
                        != Some("json")
                {
                    continue;
                }
                let revision: RevisionRecord = read_json(&revision_entry.path())?;
                if revision.document_id == document_id && is_valid_id(&revision.id) {
                    revisions
                        .entry(document_id.clone())
                        .or_default()
                        .push(revision);
                }
            }
        }
        for history in revisions.values_mut() {
            history.sort_by_key(|revision| revision.created_at);
        }
        Ok(revisions)
    }

    fn load_token(&self) -> io::Result<String> {
        let path = self.token_file();
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "authentication token must not be a symbolic link",
            )),
            Ok(_) => {
                let token = fs::read_to_string(&path)?.trim().to_string();
                if token.len() != TOKEN_BYTES * 2
                    || !token.bytes().all(|byte| byte.is_ascii_hexdigit())
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "stored authentication token is invalid",
                    ));
                }
                Ok(token)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let token = random_hex(TOKEN_BYTES)?;
                let mut options = OpenOptions::new();
                options.write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.mode(0o600);
                }
                match options.open(&path) {
                    Ok(mut file) => {
                        file.write_all(token.as_bytes())?;
                        file.sync_all()?;
                        Ok(token)
                    }
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => self.load_token(),
                    Err(error) => Err(error),
                }
            }
            Err(error) => Err(error),
        }
    }

    fn load_settings(&self) -> io::Result<AppSettings> {
        let path = self.settings_file();
        let mut settings = match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "settings file must not be a symbolic link",
                ));
            }
            Ok(_) => {
                let bytes = fs::read(&path)?;
                serde_json::from_slice::<AppSettings>(&bytes).map_err(|error| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("invalid settings: {error}"),
                    )
                })?
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => AppSettings::default(),
            Err(error) => return Err(error),
        };
        if let Some(language) = std::env::var_os("DOCFORGE_LANG") {
            settings.default_language = language.to_string_lossy().trim().to_string();
        }
        if settings.default_language.trim().is_empty()
            || settings.default_language.chars().any(char::is_control)
            || settings.default_language.len() > 64
        {
            settings.default_language = AppSettings::default().default_language;
        }
        Ok(settings)
    }

    pub(crate) fn write_json<T: Serialize>(&self, path: &Path, value: &T) -> io::Result<()> {
        if !path.starts_with(&self.root) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "refusing to write outside the data directory",
            ));
        }
        write_json_atomic(path, value)
    }

    pub(crate) fn write_bytes(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        if !path.starts_with(&self.root) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "refusing to write outside the data directory",
            ));
        }
        let parent = path.parent().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "file has no parent directory")
        })?;
        fs::create_dir_all(parent)?;
        let temp = parent.join(format!(".tmp-{}", random_hex(12)?));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
            let _ = fs::remove_file(&temp);
            return Err(error);
        }
        #[cfg(windows)]
        if path.exists() {
            fs::remove_file(path)?;
        }
        fs::rename(&temp, path)?;
        Ok(())
    }
}

/// Shared in-memory state backed by files in the selected data directory.
#[derive(Clone)]
pub struct AppState {
    pub(crate) inner: Arc<AppInner>,
}

pub(crate) struct AppInner {
    pub(crate) store: DataStore,
    pub(crate) token: String,
    pub(crate) document_edits: Mutex<()>,
    pub(crate) documents: RwLock<HashMap<String, DocumentRecord>>,
    pub(crate) uploads: RwLock<HashMap<String, UploadRecord>>,
    pub(crate) jobs: RwLock<HashMap<String, JobRecord>>,
    pub(crate) revisions: RwLock<HashMap<String, Vec<RevisionRecord>>>,
    pub(crate) event_senders: Mutex<HashMap<String, broadcast::Sender<JobRecord>>>,
    pub(crate) cancellations: Mutex<HashMap<String, Arc<AtomicBool>>>,
    pub(crate) settings: RwLock<AppSettings>,
}

impl AppState {
    /// Open (or initialize) a persistent local DocForge data directory.
    pub fn new(data_dir: impl AsRef<Path>) -> io::Result<Self> {
        let store = DataStore::new(data_dir)?;
        let token = store.load_token()?;
        let documents = store.load_documents()?;
        let uploads = store.load_uploads()?;
        let revisions = store.load_revisions()?;
        let mut jobs = store.load_jobs()?;
        for job in jobs.values_mut() {
            if matches!(job.status.as_str(), "queued" | "running") {
                job.status = "failed".to_string();
                job.stage = "interrupted".to_string();
                job.progress = 100;
                job.error = Some("The server restarted before this job completed".to_string());
                job.updated_at = now_ms();
                store.write_json(&store.job_file(&job.id)?, job)?;
            }
        }
        let settings = store.load_settings()?;
        Ok(Self {
            inner: Arc::new(AppInner {
                store,
                token,
                document_edits: Mutex::new(()),
                documents: RwLock::new(documents),
                uploads: RwLock::new(uploads),
                jobs: RwLock::new(jobs),
                revisions: RwLock::new(revisions),
                event_senders: Mutex::new(HashMap::new()),
                cancellations: Mutex::new(HashMap::new()),
                settings: RwLock::new(settings),
            }),
        })
    }

    /// Authentication token used to build the initial local URL.
    pub fn auth_token(&self) -> &str {
        &self.inner.token
    }

    /// Canonical data directory.
    pub fn data_dir(&self) -> &Path {
        self.inner.store.root()
    }

    pub(crate) async fn document(&self, id: &str) -> Option<DocumentRecord> {
        self.inner.documents.read().await.get(id).cloned()
    }

    pub(crate) async fn documents(&self) -> Vec<DocumentRecord> {
        let mut documents = self
            .inner
            .documents
            .read()
            .await
            .values()
            .cloned()
            .collect::<Vec<_>>();
        documents.sort_by_key(|document| std::cmp::Reverse(document.created_at));
        documents
    }

    pub(crate) async fn save_document(&self, document: DocumentRecord) -> io::Result<()> {
        let path = self.inner.store.document_file(&document.id)?;
        self.inner.store.write_json(&path, &document)?;
        self.inner
            .documents
            .write()
            .await
            .insert(document.id.clone(), document);
        Ok(())
    }

    pub(crate) async fn upload(&self, id: &str) -> Option<UploadRecord> {
        self.inner.uploads.read().await.get(id).cloned()
    }

    pub(crate) async fn uploads(&self) -> Vec<UploadRecord> {
        let mut uploads = self
            .inner
            .uploads
            .read()
            .await
            .values()
            .cloned()
            .collect::<Vec<_>>();
        uploads.sort_by_key(|upload| std::cmp::Reverse(upload.created_at));
        uploads
    }

    pub(crate) async fn save_upload(&self, upload: UploadRecord) -> io::Result<()> {
        let dir = self.inner.store.upload_dir(&upload.id)?;
        fs::create_dir_all(&dir)?;
        let metadata_path = self.inner.store.upload_meta(&upload.id)?;
        self.inner.store.write_json(&metadata_path, &upload)?;
        self.inner
            .uploads
            .write()
            .await
            .insert(upload.id.clone(), upload);
        Ok(())
    }

    pub(crate) async fn job(&self, id: &str) -> Option<JobRecord> {
        self.inner.jobs.read().await.get(id).cloned()
    }

    pub(crate) async fn jobs(&self) -> Vec<JobRecord> {
        let mut jobs = self
            .inner
            .jobs
            .read()
            .await
            .values()
            .cloned()
            .collect::<Vec<_>>();
        jobs.sort_by_key(|job| std::cmp::Reverse(job.created_at));
        jobs
    }

    pub(crate) async fn create_job(&self, job: JobRecord) -> io::Result<()> {
        let directory = self.inner.store.job_dir(&job.id)?;
        fs::create_dir_all(directory.join("files"))?;
        self.inner
            .store
            .write_json(&self.inner.store.job_file(&job.id)?, &job)?;
        self.inner
            .jobs
            .write()
            .await
            .insert(job.id.clone(), job.clone());
        self.inner
            .cancellations
            .lock()
            .await
            .insert(job.id.clone(), Arc::new(AtomicBool::new(false)));
        self.event_sender(&job.id).await;
        Ok(())
    }

    pub(crate) async fn request_job_cancel(&self, id: &str) -> io::Result<JobRecord> {
        let current = self
            .job(id)
            .await
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "job not found"))?;
        if matches!(current.status.as_str(), "done" | "failed") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "job is already finished",
            ));
        }
        let cancellation = self
            .inner
            .cancellations
            .lock()
            .await
            .get(id)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "job cannot be cancelled"))?;
        cancellation.store(true, Ordering::Release);
        self.update_job(id, |job| {
            if !matches!(job.status.as_str(), "done" | "failed") {
                job.stage = "cancelling".to_string();
            }
        })
        .await
    }

    pub(crate) async fn job_cancel_flag(&self, id: &str) -> Option<Arc<AtomicBool>> {
        self.inner.cancellations.lock().await.get(id).cloned()
    }

    pub(crate) async fn job_cancel_requested(&self, id: &str) -> bool {
        self.inner
            .cancellations
            .lock()
            .await
            .get(id)
            .is_some_and(|cancellation| cancellation.load(Ordering::Acquire))
    }

    pub(crate) async fn update_job<F>(&self, id: &str, update: F) -> io::Result<JobRecord>
    where
        F: FnOnce(&mut JobRecord),
    {
        let job = {
            let mut jobs = self.inner.jobs.write().await;
            let mut job = jobs
                .get(id)
                .cloned()
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "job not found"))?;
            update(&mut job);
            job.updated_at = now_ms();
            job.progress = job.progress.min(100);
            self.inner
                .store
                .write_json(&self.inner.store.job_file(id)?, &job)?;
            jobs.insert(id.to_string(), job.clone());
            job
        };
        if let Some(sender) = self.inner.event_senders.lock().await.get(id).cloned() {
            let _ = sender.send(job.clone());
        }
        Ok(job)
    }

    pub(crate) async fn event_sender(&self, id: &str) -> broadcast::Sender<JobRecord> {
        let mut senders = self.inner.event_senders.lock().await;
        senders
            .entry(id.to_string())
            .or_insert_with(|| broadcast::channel(JOB_EVENT_CAPACITY).0)
            .clone()
    }

    pub(crate) async fn subscribe_job(&self, id: &str) -> broadcast::Receiver<JobRecord> {
        self.event_sender(id).await.subscribe()
    }

    pub(crate) async fn revisions(&self, document_id: &str) -> Vec<RevisionRecord> {
        self.inner
            .revisions
            .read()
            .await
            .get(document_id)
            .cloned()
            .unwrap_or_default()
    }

    pub(crate) async fn save_revision(&self, revision: RevisionRecord) -> io::Result<()> {
        let path = self
            .inner
            .store
            .revision_file(&revision.document_id, &revision.id)?;
        self.inner.store.write_json(&path, &revision)?;
        self.inner
            .revisions
            .write()
            .await
            .entry(revision.document_id.clone())
            .or_default()
            .push(revision);
        Ok(())
    }

    pub(crate) async fn settings(&self) -> AppSettings {
        self.inner.settings.read().await.clone()
    }

    pub(crate) async fn save_settings(&self, settings: AppSettings) -> io::Result<()> {
        let path = self.inner.store.settings_file();
        self.inner.store.write_json(&path, &settings)?;
        *self.inner.settings.write().await = settings;
        Ok(())
    }
}

pub(crate) fn default_data_dir(explicit: Option<PathBuf>) -> PathBuf {
    explicit
        .or_else(|| {
            std::env::var_os("DOCFORGE_DATA_DIR")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        })
        .or_else(platform_data_dir)
        .unwrap_or_else(|| PathBuf::from("./docforge-data"))
}

#[cfg(windows)]
fn platform_data_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .map(|path| path.join("DocForge"))
}

#[cfg(target_os = "macos")]
fn platform_data_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .map(|path| path.join("Library/Application Support/DocForge"))
}

#[cfg(all(not(windows), not(target_os = "macos")))]
fn platform_data_dir() -> Option<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(xdg).join("DocForge"));
    }
    std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .map(|path| path.join(".local/share/DocForge"))
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64
}

pub(crate) fn random_id() -> io::Result<String> {
    random_hex(16)
}

fn random_hex(bytes: usize) -> io::Result<String> {
    let mut value = vec![0_u8; bytes];
    getrandom::fill(&mut value)
        .map_err(|error| io::Error::other(format!("OS random source failed: {error}")))?;
    let mut encoded = String::with_capacity(bytes * 2);
    for byte in value {
        use std::fmt::Write as _;
        let _ = write!(encoded, "{byte:02x}");
    }
    Ok(encoded)
}

pub(crate) fn validate_id(id: &str) -> io::Result<()> {
    if is_valid_id(id) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid identifier",
        ))
    }
}

fn is_valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn validate_safe_filename(name: &str) -> io::Result<()> {
    let path = Path::new(name);
    if name.is_empty()
        || name == "."
        || name == ".."
        || path.components().count() != 1
        || !matches!(path.components().next(), Some(Component::Normal(_)))
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid file name",
        ));
    }
    Ok(())
}

fn is_regular_file(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(metadata.file_type().is_file()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<T> {
    let bytes = fs::read(path)?;
    serde_json::from_slice(&bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let parent = path.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "JSON file has no parent directory",
        )
    })?;
    fs::create_dir_all(parent)?;
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
    let temp = parent.join(format!(".tmp-{}", random_hex(12)?));
    let mut file: File = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    if let Err(error) = file.write_all(&bytes).and_then(|()| file.sync_all()) {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    #[cfg(windows)]
    if path.exists() {
        fs::remove_file(path)?;
    }
    fs::rename(&temp, path)?;
    Ok(())
}
