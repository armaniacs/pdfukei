//! Background speculative execution core: option fingerprints, LRU result cache,
//! cooperative cancellation, join-in-progress, and a resource-capped worker pool.
//!
//! The core is UI-agnostic so both the Tauri GUI and deterministic tests can
//! drive it. Speculative work only ever executes local processing (split +
//! scan cleanup + local OCR when the model already exists); network stages
//! such as OpenAI-compatible metadata or model downloads are never executed.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::UNIX_EPOCH;

use lopdf::Document;
use sha2::{Digest, Sha256};

use crate::clean::{CleanMode, CleanOptions, MarginMode, PageCleanModeOverride};
use crate::detector::{DetectedDirection, DirectionMode};
use crate::error::{PdfukeiError, Result};
use crate::ocr::{OcrDocumentResult, OcrOptions};
use crate::preview::RenderedPreview;
use crate::splitter::{SplitOptions, SplitReport};

#[cfg(test)]
static PREVIEW_SERIALIZE_HOOK: Mutex<Option<Box<dyn FnOnce() + Send>>> = Mutex::new(None);

/// Maximum number of cached speculative results.
pub const SPECULATIVE_MAX_ENTRIES: usize = 2;
/// Maximum approximate memory retained by the speculative cache (256 MiB).
pub const SPECULATIVE_MAX_BYTES: usize = 256 * 1024 * 1024;

/// Fingerprint of one speculative job.
///
/// Only inputs that affect the generated PDF content are included; output
/// directory, overwrite (`force`) and AI-provider settings are deliberately
/// excluded so changing them does not discard a valid cached result.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SpeculativeKey {
    pub canonical_input_path: PathBuf,
    pub file_size: u64,
    pub modified_ns: u128,
    /// Full digest including local-OCR options (used for exact execution reuse).
    pub options_digest: [u8; 32],
    /// Split/clean-only digest excluding OCR options (used by After previews).
    pub preview_digest: [u8; 32],
}

impl SpeculativeKey {
    /// Build a fingerprint from the input file metadata and content-affecting options.
    pub fn new(
        input: &Path,
        options: &SplitOptions,
        ocr_options: Option<&OcrOptions>,
    ) -> Result<Self> {
        let canonical = std::fs::canonicalize(input).unwrap_or_else(|_| input.to_path_buf());
        let metadata = std::fs::metadata(input).map_err(|source| PdfukeiError::Io {
            path: input.to_path_buf(),
            source,
        })?;
        let modified_ns = metadata
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        Ok(Self {
            canonical_input_path: canonical,
            file_size: metadata.len(),
            modified_ns,
            options_digest: compute_options_digest(options, ocr_options),
            preview_digest: compute_preview_digest(options),
        })
    }

    /// Build from explicit fields (useful for tests and cache lookups without disk I/O).
    pub fn from_parts(
        canonical_input_path: PathBuf,
        file_size: u64,
        modified_ns: u128,
        options_digest: [u8; 32],
    ) -> Self {
        Self {
            canonical_input_path,
            file_size,
            modified_ns,
            options_digest,
            preview_digest: options_digest,
        }
    }

    /// True when both keys refer to the same file snapshot and split/clean
    /// options, regardless of local-OCR engine/model options.
    fn preview_matches(&self, query: &Self) -> bool {
        self.canonical_input_path == query.canonical_input_path
            && self.file_size == query.file_size
            && self.modified_ns == query.modified_ns
            && self.preview_digest == query.preview_digest
    }

    /// Canonical input path used to cancel jobs when a file is removed.
    pub fn canonical_path(&self) -> &Path {
        &self.canonical_input_path
    }
}

fn digest_str(h: &mut Sha256, s: &str) {
    h.update((s.len() as u64).to_le_bytes());
    h.update(s.as_bytes());
}

fn digest_f64(h: &mut Sha256, v: f64) {
    let norm = if v == 0.0 { 0.0f64 } else { v };
    h.update(norm.to_bits().to_le_bytes());
}

fn digest_split_clean_options(h: &mut Sha256, options: &SplitOptions) {
    digest_str(h, "split-v1");
    h.update([u8::from(options.rtl)]);
    digest_str(h, direction_mode_code(options.direction_mode));
    digest_f64(h, options.ratio);
    digest_f64(h, options.overlap);
    h.update([u8::from(options.no_visual)]);
    h.update([u8::from(options.no_split)]);
    digest_f64(h, options.gutter_threshold);
    h.update([u8::from(options.drop_blank_pages)]);
    h.update([u8::from(options.prune_dropped_pages)]);
    h.update([u8::from(options.redact_hidden)]);
    for (&page, ov) in &options.page_overrides {
        h.update((page as u64).to_le_bytes());
        digest_str(h, ov.as_code());
    }

    digest_str(h, "clean-v1");
    digest_clean_options(h, &options.clean);
}

fn finalize_digest(h: Sha256) -> [u8; 32] {
    let digest = h.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// Digest of split/clean options only (stable across OCR option changes).
pub fn compute_preview_digest(options: &SplitOptions) -> [u8; 32] {
    let mut h = Sha256::new();
    digest_split_clean_options(&mut h, options);
    finalize_digest(h)
}

/// Digest of all content-affecting split/clean/local-OCR options.
pub fn compute_options_digest(
    options: &SplitOptions,
    ocr_options: Option<&OcrOptions>,
) -> [u8; 32] {
    let mut h = Sha256::new();
    digest_split_clean_options(&mut h, options);

    match ocr_options {
        Some(ocr) => {
            digest_str(&mut h, "ocr-v1");
            digest_str(&mut h, &ocr.engine);
            match &ocr.model {
                Some(model) => {
                    h.update([1]);
                    digest_str(&mut h, model);
                }
                None => h.update([0]),
            }
            match &ocr.model_dir {
                Some(dir) => {
                    h.update([1]);
                    digest_str(&mut h, &dir.to_string_lossy());
                }
                None => h.update([0]),
            }
            digest_f64(&mut h, ocr.min_score);
            digest_f64(&mut h, f64::from(ocr.dpi));
        }
        None => digest_str(&mut h, "ocr-none"),
    }

    finalize_digest(h)
}

fn direction_mode_code(mode: DirectionMode) -> &'static str {
    match mode {
        DirectionMode::Auto => "auto",
        DirectionMode::Ltr => "ltr",
        DirectionMode::Rtl => "rtl",
    }
}

fn margin_mode_code(mode: MarginMode) -> &'static str {
    match mode {
        MarginMode::KeepSize => "keep-size",
        MarginMode::Trim => "trim",
        MarginMode::A4 => "a4",
        MarginMode::B5 => "b5",
    }
}

fn clean_mode_code(mode: CleanMode) -> &'static str {
    match mode {
        CleanMode::Auto => "auto",
        CleanMode::Gray => "gray",
        CleanMode::Mono => "mono",
    }
}

fn page_mode_code(mode: PageCleanModeOverride) -> &'static str {
    match mode {
        PageCleanModeOverride::Auto => "auto",
        PageCleanModeOverride::Gray => "gray",
        PageCleanModeOverride::Mono => "mono",
        PageCleanModeOverride::Off => "off",
    }
}

fn digest_clean_options(h: &mut Sha256, clean: &CleanOptions) {
    let flags = [
        clean.auto_rotate,
        clean.adaptive_gutter,
        clean.deskew,
        clean.crop_border,
        clean.unify_margins,
        clean.whiten,
        clean.despeckle,
    ];
    for flag in flags {
        h.update([u8::from(flag)]);
    }
    digest_str(h, margin_mode_code(clean.margin_mode));
    digest_f64(h, clean.whiten_strength);
    digest_str(h, clean_mode_code(clean.mode));
    digest_f64(h, f64::from(clean.dpi));
    for (&page, rot) in &clean.rotate_pages {
        h.update((page as u64).to_le_bytes());
        h.update(rot.degrees().to_le_bytes());
    }
    for (&page, ov) in &clean.page_overrides {
        h.update((page as u64).to_le_bytes());
        match ov.content_box {
            Some(rect) => {
                h.update([1]);
                for value in [rect.x0, rect.y0, rect.x1, rect.y1] {
                    digest_f64(h, value);
                }
            }
            None => h.update([0]),
        }
        h.update([u8::from(ov.no_clean)]);
        match ov.mode {
            Some(mode) => {
                h.update([1]);
                digest_str(h, page_mode_code(mode));
            }
            None => h.update([0]),
        }
    }
}

/// Cached output of one speculative local run.
#[derive(Debug)]
pub struct SpeculativeResult {
    pub document: Document,
    pub report: SplitReport,
    pub ocr: Option<OcrDocumentResult>,
    /// Estimated retained memory used by the LRU byte budget.
    pub approx_bytes: usize,
}

impl SpeculativeResult {
    /// Construct a result with an explicit memory estimate.
    pub fn with_approx_bytes(
        document: Document,
        report: SplitReport,
        ocr: Option<OcrDocumentResult>,
        approx_bytes: usize,
    ) -> Self {
        Self {
            document,
            report,
            ocr,
            approx_bytes,
        }
    }
}

fn estimate_result_bytes(
    input_bytes: usize,
    document: &Document,
    report: &SplitReport,
    ocr: Option<&OcrDocumentResult>,
) -> usize {
    // Estimate retained memory from the actual parsed document streams and
    // small per-object/report overhead. Avoid a flat per-page multiplier:
    // large scanned PDFs keep their compressed streams in memory and would
    // otherwise exceed the 256 MiB cache budget by page count alone.
    let stream_bytes: usize = document
        .objects
        .values()
        .map(|obj| match obj {
            lopdf::Object::Stream(stream) => stream.content.len(),
            _ => 0,
        })
        .sum();
    let doc_bytes = input_bytes.max(stream_bytes);
    let object_overhead = document.objects.len().saturating_mul(512);
    let report_bytes = report
        .output_layout
        .len()
        .saturating_add(report.detections.len())
        .saturating_mul(256);
    let ocr_est = ocr
        .map(|o| o.pages.len().saturating_mul(64 * 1024))
        .unwrap_or(0);
    doc_bytes
        .saturating_add(object_overhead)
        .saturating_add(report_bytes)
        .saturating_add(ocr_est)
}

/// Bounded LRU cache (default: at most 2 results and 256 MiB estimated memory).
#[derive(Debug)]
pub struct SpeculativeCache {
    max_entries: usize,
    max_bytes: usize,
    entries: VecDeque<CacheEntry>,
}

#[derive(Debug)]
struct CacheEntry {
    key: SpeculativeKey,
    result: Arc<Mutex<Option<SpeculativeResult>>>,
    approx_bytes: usize,
}

impl Default for SpeculativeCache {
    fn default() -> Self {
        Self::new(SPECULATIVE_MAX_ENTRIES, SPECULATIVE_MAX_BYTES)
    }
}

impl SpeculativeCache {
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            max_entries,
            max_bytes,
            entries: VecDeque::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn total_bytes(&self) -> usize {
        self.entries.iter().map(|e| e.approx_bytes).sum()
    }

    pub fn contains(&self, key: &SpeculativeKey) -> bool {
        self.entries.iter().any(|e| &e.key == key)
    }

    /// Whether a single result can be retained within the cache limits.
    fn can_fit(&self, approx_bytes: usize) -> bool {
        self.max_entries > 0 && approx_bytes <= self.max_bytes
    }

    /// Insert a result, evicting the oldest entries until both caps are met.
    pub fn insert(&mut self, key: SpeculativeKey, result: SpeculativeResult) {
        let approx_bytes = result.approx_bytes;
        let cell = Arc::new(Mutex::new(Some(result)));
        self.insert_shared(key, cell, approx_bytes);
    }

    fn insert_shared(
        &mut self,
        key: SpeculativeKey,
        result: Arc<Mutex<Option<SpeculativeResult>>>,
        approx_bytes: usize,
    ) {
        self.entries.retain(|e| e.key != key);
        self.entries.push_back(CacheEntry {
            key,
            result,
            approx_bytes,
        });
        while !self.entries.is_empty()
            && (self.entries.len() > self.max_entries || self.total_bytes() > self.max_bytes)
        {
            self.entries.pop_front();
        }
    }

    /// Remove and return a cached result (cache hit path).
    pub fn take(&mut self, key: &SpeculativeKey) -> Option<SpeculativeResult> {
        let pos = self.entries.iter().position(|e| &e.key == key)?;
        let entry = self.entries.remove(pos)?;
        entry
            .result
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }

    /// Find a cached result for preview lookup and mark it most-recently used.
    /// Exact key matches win; otherwise match on the OCR-independent preview
    /// fingerprint.
    fn find_cell_for_preview(
        &mut self,
        query: &SpeculativeKey,
    ) -> Option<Arc<Mutex<Option<SpeculativeResult>>>> {
        let pos = self
            .entries
            .iter()
            .position(|e| &e.key == query)
            .or_else(|| {
                self.entries
                    .iter()
                    .rposition(|e| e.key.preview_matches(query))
            })?;
        let entry = self.entries.remove(pos)?;
        let cell = Arc::clone(&entry.result);
        self.entries.push_back(entry);
        Some(cell)
    }

    /// Run `f` with a cached result and mark it most-recently used.
    pub fn with_cached_mut<R>(
        &mut self,
        key: &SpeculativeKey,
        f: impl FnOnce(&mut SpeculativeResult) -> R,
    ) -> Option<R> {
        let pos = self.entries.iter().position(|e| &e.key == key)?;
        let entry = self.entries.remove(pos)?;
        self.entries.push_back(entry);
        let cell = &self.entries.back()?.result;
        let mut guard = cell.lock().unwrap_or_else(|e| e.into_inner());
        let result = guard.as_mut()?;
        Some(f(result))
    }

    /// Remove all cached entries whose input path matches `path`.
    pub fn remove_by_path(&mut self, path: &Path) -> usize {
        let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let before = self.entries.len();
        self.entries.retain(|e| {
            e.key.canonical_input_path != canonical && e.key.canonical_input_path != path
        });
        before - self.entries.len()
    }

    /// Remove cached entries whose canonical path equals `canonical_path`.
    pub fn remove_by_canonical_path(&mut self, canonical_path: &Path) -> usize {
        let before = self.entries.len();
        self.entries
            .retain(|e| e.key.canonical_input_path != canonical_path);
        before - self.entries.len()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// Outcome of scheduling a speculative job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduleOutcome {
    Started,
    AlreadyRunning,
    AlreadyCached,
}

/// State of a key in the speculative manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeculativeStatus {
    Missing,
    Running,
    Ready,
}

#[derive(Debug)]
enum JobOutcome {
    Success,
    Cancelled,
    Failed(String),
}

#[derive(Debug)]
struct RunningJob {
    id: u64,
    cancel: Arc<AtomicBool>,
    outcome: Mutex<Option<JobOutcome>>,
    cvar: Condvar,
    /// Shared result slot. The cache holds an `Arc` to the same slot when the
    /// result fits; a waiting joiner still gets it even if LRU evicts the
    /// cache entry before the joiner wakes up.
    result: Arc<Mutex<Option<SpeculativeResult>>>,
}

impl RunningJob {
    fn finish(&self, outcome: JobOutcome) {
        let mut slot = self.outcome.lock().unwrap_or_else(|e| e.into_inner());
        *slot = Some(outcome);
        self.cvar.notify_all();
    }

    fn wait_outcome(&self) -> JobOutcome {
        let mut slot = self.outcome.lock().unwrap_or_else(|e| e.into_inner());
        while slot.is_none() {
            slot = self.cvar.wait(slot).unwrap_or_else(|e| e.into_inner());
        }
        match slot.as_ref() {
            Some(JobOutcome::Success) => JobOutcome::Success,
            Some(JobOutcome::Cancelled) => JobOutcome::Cancelled,
            Some(JobOutcome::Failed(msg)) => JobOutcome::Failed(msg.clone()),
            None => JobOutcome::Cancelled,
        }
    }
}

#[derive(Debug)]
struct ManagerInner {
    cache: SpeculativeCache,
    running: HashMap<SpeculativeKey, Arc<RunningJob>>,
    next_id: u64,
}

/// Shared speculative manager owning the LRU cache, running jobs, and a
/// dedicated `rayon` thread pool sized to half the logical cores (minimum 1).
#[derive(Debug)]
pub struct SpeculativeManager {
    inner: Arc<Mutex<ManagerInner>>,
    pool: Option<rayon::ThreadPool>,
    thread_count: usize,
}

impl Default for SpeculativeManager {
    fn default() -> Self {
        Self::new()
    }
}

impl SpeculativeManager {
    pub fn new() -> Self {
        let threads = speculative_thread_count();
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|i| format!("pdfukei-spec-{i}"))
            .build()
            .ok();
        Self {
            inner: Arc::new(Mutex::new(ManagerInner {
                cache: SpeculativeCache::default(),
                running: HashMap::new(),
                next_id: 1,
            })),
            pool,
            thread_count: threads,
        }
    }

    /// Configured worker thread count `(logical cores / 2).max(1)`.
    pub fn thread_count(&self) -> usize {
        self.thread_count
    }

    /// Current cached entry count.
    pub fn cached_len(&self) -> usize {
        self.lock_inner().cache.len()
    }

    /// Current cached estimated bytes.
    pub fn cached_bytes(&self) -> usize {
        self.lock_inner().cache.total_bytes()
    }

    fn lock_inner(&self) -> std::sync::MutexGuard<'_, ManagerInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn status(&self, key: &SpeculativeKey) -> SpeculativeStatus {
        let inner = self.lock_inner();
        if inner.cache.contains(key) {
            SpeculativeStatus::Ready
        } else if inner.running.contains_key(key) {
            SpeculativeStatus::Running
        } else {
            SpeculativeStatus::Missing
        }
    }

    /// Schedule a local speculative job on the dedicated worker pool.
    ///
    /// - A cached key returns [`ScheduleOutcome::AlreadyCached`].
    /// - A running key returns [`ScheduleOutcome::AlreadyRunning`] (deduplicated).
    /// - Scheduling a new key for the same file cancels older running jobs for that file.
    pub fn schedule<F>(&self, key: SpeculativeKey, job_fn: F) -> ScheduleOutcome
    where
        F: FnOnce(&AtomicBool) -> Result<SpeculativeResult> + Send + 'static,
    {
        let (job, run_key) = {
            let mut inner = self.lock_inner();
            if inner.cache.contains(&key) {
                return ScheduleOutcome::AlreadyCached;
            }
            if inner.running.contains_key(&key) {
                return ScheduleOutcome::AlreadyRunning;
            }
            // A file/options change or re-inspection supersedes older jobs for the same file.
            // Remove superseded jobs from the running map so an A→B→A reschedule can start a
            // fresh A job immediately while the old job is still winding down.
            let stale_keys: Vec<SpeculativeKey> = inner
                .running
                .iter()
                .filter(|(old_key, _)| {
                    old_key.canonical_input_path == key.canonical_input_path && *old_key != &key
                })
                .map(|(old_key, _)| old_key.clone())
                .collect();
            for old_key in stale_keys {
                if let Some(old_job) = inner.running.remove(&old_key) {
                    old_job.cancel.store(true, Ordering::SeqCst);
                }
            }
            let id = inner.next_id;
            inner.next_id += 1;
            let job = Arc::new(RunningJob {
                id,
                cancel: Arc::new(AtomicBool::new(false)),
                outcome: Mutex::new(None),
                cvar: Condvar::new(),
                result: Arc::new(Mutex::new(None)),
            });
            inner.running.insert(key.clone(), Arc::clone(&job));
            (job, key)
        };

        let inner = Arc::clone(&self.inner);
        let job_for_task = Arc::clone(&job);
        let run = move || {
            let result = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                job_fn(&job_for_task.cancel)
            })) {
                Ok(result) => result,
                Err(payload) => Err(PdfukeiError::Speculative(format!(
                    "speculative job panicked: {}",
                    panic_payload_message(payload.as_ref())
                ))),
            };
            let outcome = if job_for_task.cancel.load(Ordering::SeqCst) {
                JobOutcome::Cancelled
            } else {
                match result {
                    Ok(result) => {
                        let approx_bytes = result.approx_bytes;
                        {
                            let mut slot = job_for_task
                                .result
                                .lock()
                                .unwrap_or_else(|e| e.into_inner());
                            *slot = Some(result);
                        }
                        let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                        if guard
                            .running
                            .get(&run_key)
                            .is_some_and(|current| current.id == job_for_task.id)
                        {
                            guard.running.remove(&run_key);
                        }
                        if job_for_task.cancel.load(Ordering::SeqCst) {
                            JobOutcome::Cancelled
                        } else {
                            if guard.cache.can_fit(approx_bytes) {
                                guard.cache.insert_shared(
                                    run_key.clone(),
                                    Arc::clone(&job_for_task.result),
                                    approx_bytes,
                                );
                            }
                            JobOutcome::Success
                        }
                    }
                    Err(PdfukeiError::CleanCancelled) => JobOutcome::Cancelled,
                    Err(err) => JobOutcome::Failed(format!("{err}")),
                }
            };
            {
                let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                if guard
                    .running
                    .get(&run_key)
                    .is_some_and(|current| current.id == job_for_task.id)
                {
                    guard.running.remove(&run_key);
                }
            }
            job_for_task.finish(outcome);
        };

        if let Some(pool) = &self.pool {
            pool.spawn(run);
        } else {
            rayon::spawn(run);
        }
        ScheduleOutcome::Started
    }

    /// Take a ready cached result, or join an in-progress job for the same key.
    ///
    /// Returns `None` when there is neither a cached result nor a running job.
    pub fn take_or_join(&self, key: &SpeculativeKey) -> Option<Result<SpeculativeResult>> {
        let job = {
            let mut inner = self.lock_inner();
            if let Some(result) = inner.cache.take(key) {
                return Some(Ok(result));
            }
            inner.running.get(key).cloned()
        };
        let job = job?;
        match job.wait_outcome() {
            JobOutcome::Success => {
                let mut inner = self.lock_inner();
                if let Some(result) = inner.cache.take(key) {
                    return Some(Ok(result));
                }
                drop(inner);
                match job.result.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    Some(result) => Some(Ok(result)),
                    None => Some(Err(PdfukeiError::Speculative(
                        "speculative result was already consumed".to_string(),
                    ))),
                }
            }
            JobOutcome::Cancelled => Some(Err(PdfukeiError::CleanCancelled)),
            JobOutcome::Failed(msg) => Some(Err(PdfukeiError::Speculative(msg))),
        }
    }

    /// Cancel a running job and remove any cached entry for `key` immediately.
    pub fn cancel(&self, key: &SpeculativeKey) -> bool {
        let mut inner = self.lock_inner();
        let cached = inner.cache.take(key).is_some();
        let cancel_flag = inner
            .running
            .get(key)
            .map(|job| {
                job.cancel.store(true, Ordering::SeqCst);
                true
            })
            .unwrap_or(false);
        cached || cancel_flag
    }

    /// Cancel all running jobs and drop cached results for one input file
    /// (called when the file is removed from the GUI queue).
    pub fn cancel_and_remove_file(&self, path: &Path) -> usize {
        let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let mut inner = self.lock_inner();
        for (key, job) in inner.running.iter() {
            if key.canonical_input_path == canonical || key.canonical_input_path == path {
                job.cancel.store(true, Ordering::SeqCst);
            }
        }
        let removed = inner.cache.remove_by_canonical_path(&canonical);
        removed + inner.cache.remove_by_path(path)
    }

    /// Cancel everything and release all cached results (window close).
    pub fn cancel_all_and_clear(&self) {
        let mut inner = self.lock_inner();
        for job in inner.running.values() {
            job.cancel.store(true, Ordering::SeqCst);
        }
        inner.cache.clear();
    }

    /// Look up a cached result without consuming it and render one page preview.
    ///
    /// Used by `render_cleaned_page_preview` so After previews reuse speculative
    /// split/cleanup results instead of recomputing them.
    pub fn render_cached_preview(
        &self,
        key: &SpeculativeKey,
        output_page_number: usize,
        max_width: f32,
    ) -> Option<Result<RenderedPreview>> {
        if output_page_number == 0 {
            return Some(Err(PdfukeiError::ZeroPageNumber {
                flag: "output_page_number",
            }));
        }
        let cell = {
            let mut inner = self.lock_inner();
            inner.cache.find_cell_for_preview(key)?
        };
        #[cfg(test)]
        {
            let hook = PREVIEW_SERIALIZE_HOOK
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            if let Some(hook) = hook {
                hook();
            }
        }
        let mut bytes = Vec::new();
        {
            let mut guard = cell.lock().unwrap_or_else(|e| e.into_inner());
            let cached = guard.as_mut()?;
            if cached.document.save_to(&mut bytes).is_err() {
                return None;
            }
        }
        Some(crate::preview::render_pdf_bytes_to_preview(
            bytes,
            output_page_number,
            max_width,
        ))
    }

    /// Put a previously consumed result back into the cache (respecting LRU
    /// limits). Used by GUI batch processing when a later validation/AI step
    /// fails before the result is committed to disk.
    pub fn restore_cached(&self, key: SpeculativeKey, result: SpeculativeResult) {
        self.lock_inner().cache.insert(key, result);
    }

    /// Test/diagnostic helper: insert a ready result directly into the cache.
    pub fn insert_cached(&self, key: SpeculativeKey, result: SpeculativeResult) {
        self.lock_inner().cache.insert(key, result);
    }
}

fn panic_payload_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

/// Configured dedicated worker threads: `(logical cores / 2).max(1)`.
pub fn speculative_thread_count() -> usize {
    (std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        / 2)
    .max(1)
}

/// Check whether the requested OCR model already exists locally (no network check).
pub fn ocr_model_ready_locally(options: &OcrOptions) -> bool {
    let registry = crate::ocr::engine::registry();
    let Ok((_desc, variant)) =
        crate::ocr::engine::resolve_engine(&registry, &options.engine, options.model.as_deref())
    else {
        return false;
    };
    match options.engine.as_str() {
        "orono-tiny" => {
            let ctx = crate::ocr::orono_model_store::OronoStoreContext::from_process_env(
                options.model_dir.clone(),
            );
            let files = [
                "koume_int8_light.onnx",
                "kibinago_v_int8.onnx",
                "kibinago_h_int8.onnx",
                "vocab.json",
            ];
            let has_all = |dir: &Path| {
                files.iter().all(|name| {
                    std::fs::metadata(dir.join(name))
                        .map(|m| m.is_file() && m.len() > 0)
                        .unwrap_or(false)
                })
            };
            let layout_ok = |root: &Path| has_all(root) || has_all(&root.join("orono-tiny"));
            if ctx.explicit_dir.is_some() {
                return ctx.explicit_dir.as_deref().is_some_and(layout_ok);
            }
            if ctx.env_dir.as_deref().is_some_and(layout_ok) {
                return true;
            }
            if ctx.bundled_dirs.iter().any(|d| layout_ok(d)) {
                return true;
            }
            ctx.cache_dir
                .as_deref()
                .is_some_and(|root| has_all(&root.join("orono-tiny")))
        }
        "pp-ocrv6" => {
            let Ok(variant) = variant.parse::<crate::ocr::model_store::OcrModelVariant>() else {
                return false;
            };
            let ctx = crate::ocr::model_store::ModelStoreContext::from_process_env(
                options.model_dir.clone(),
            );
            let stage_ok = |det: &Path, rec: &Path| {
                let need = |dir: &Path| {
                    ["inference.onnx", "inference.yml"].iter().all(|name| {
                        std::fs::metadata(dir.join(name))
                            .map(|m| m.is_file() && m.len() > 0)
                            .unwrap_or(false)
                    })
                };
                need(det) && need(rec)
            };
            let root_ok = |root: &Path, allow_direct: bool| {
                let official_det = root.join(variant.official_det_dir_name());
                let official_rec = root.join(variant.official_rec_dir_name());
                if stage_ok(&official_det, &official_rec) {
                    return true;
                }
                let sub = root.join(variant.as_code());
                if stage_ok(&sub.join("det"), &sub.join("rec")) {
                    return true;
                }
                allow_direct && stage_ok(&root.join("det"), &root.join("rec"))
            };
            if ctx.explicit_dir.is_some() {
                return ctx
                    .explicit_dir
                    .as_deref()
                    .is_some_and(|root| root_ok(root, true));
            }
            if ctx
                .env_dir
                .as_deref()
                .is_some_and(|root| root_ok(root, true))
            {
                return true;
            }
            if ctx.bundled_dirs.iter().any(|root| root_ok(root, false)) {
                return true;
            }
            ctx.cache_dir.as_deref().is_some_and(|root| {
                stage_ok(
                    &root.join(variant.official_det_dir_name()),
                    &root.join(variant.official_rec_dir_name()),
                )
            })
        }
        _ => false,
    }
}

/// Run the local-only speculative stage (split + cleanup + local OCR when the
/// model already exists). Never writes files and never performs network I/O.
pub fn run_local_speculative_stage(
    raw_bytes: Vec<u8>,
    options: &SplitOptions,
    ocr_options: Option<&OcrOptions>,
    cancel: &AtomicBool,
) -> Result<SpeculativeResult> {
    if cancel.load(Ordering::Relaxed) {
        return Err(PdfukeiError::CleanCancelled);
    }
    let input_bytes = raw_bytes.len();
    let (mut document, report) =
        crate::splitter::split_pdf_bytes_with_cancel(raw_bytes, options, Some(cancel))?;
    let mut ocr = None;
    if let Some(ocr_opts) = ocr_options {
        if cancel.load(Ordering::Relaxed) {
            return Err(PdfukeiError::CleanCancelled);
        }
        // Never download models from a speculative job.
        if ocr_model_ready_locally(ocr_opts) {
            let mut backend = crate::ocr::engine::build_local_backend(ocr_opts)?;
            let extracted = crate::ocr::extract_ocr_on_split_document_with_progress_and_cancel(
                &mut document,
                &report.output_layout,
                ocr_opts,
                &mut *backend,
                None,
                Some(cancel),
            )?;
            ocr = Some(extracted);
        }
    }
    let approx_bytes = estimate_result_bytes(input_bytes, &document, &report, ocr.as_ref());
    Ok(SpeculativeResult {
        document,
        report,
        ocr,
        approx_bytes,
    })
}

/// Convenience helper to build a split report only (tests).
#[doc(hidden)]
pub fn empty_split_report() -> SplitReport {
    SplitReport {
        input_pages: 0,
        output_pages: 0,
        split_count: 0,
        dropped_count: 0,
        detected_direction: DetectedDirection::Unknown,
        effective_rtl: false,
        direction_reason: String::new(),
        detections: Vec::new(),
        output_layout: Vec::new(),
        clean: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::dictionary;

    #[test]
    fn estimate_result_bytes_does_not_overcount_pages() {
        let mut report = empty_split_report();
        report.output_pages = 70;
        let est = estimate_result_bytes(1024 * 1024, &Document::new(), &report, None);
        assert!(est < SPECULATIVE_MAX_BYTES);
        assert!(est < 70 * 4 * 1024 * 1024);
    }

    #[test]
    fn preview_serialization_does_not_hold_manager_lock() {
        use std::sync::mpsc;
        use std::time::Duration;

        let manager = Arc::new(SpeculativeManager::new());
        let key = SpeculativeKey::from_parts(PathBuf::from("/tmp/lock.pdf"), 10, 1, [7; 32]);
        let (input_tx, input_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        *PREVIEW_SERIALIZE_HOOK
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(Box::new(move || {
            input_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        }));
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let page_id = doc.add_object(lopdf::dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 100.into(), 100.into()],
        });
        doc.objects.insert(
            pages_id,
            lopdf::Object::Dictionary(lopdf::dictionary! {
                "Type" => "Pages",
                "Kids" => vec![lopdf::Object::Reference(page_id)],
                "Count" => 1,
            }),
        );
        let catalog_id =
            doc.add_object(lopdf::dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog_id);
        manager.insert_cached(
            key.clone(),
            SpeculativeResult::with_approx_bytes(doc, empty_split_report(), None, 1024),
        );

        let mgr = Arc::clone(&manager);
        let preview_key = key.clone();
        let preview = std::thread::spawn(move || mgr.render_cached_preview(&preview_key, 1, 100.0));
        input_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("preview reached serialization");

        let mgr = Arc::clone(&manager);
        let status_key = key.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            tx.send(mgr.status(&status_key)).unwrap();
        });
        let status = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("status must not block during preview serialization");
        assert_eq!(status, SpeculativeStatus::Ready);
        release_tx.send(()).unwrap();
        let rendered = preview
            .join()
            .unwrap()
            .expect("preview result")
            .expect("png");
        assert!(rendered.png_bytes.starts_with(&[0x89, b'P', b'N', b'G']));
    }
}
