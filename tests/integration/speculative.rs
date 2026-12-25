//! PBI-07 core tests: speculative fingerprints, LRU cache, cancellation,
//! join-in-progress, local-only OCR policy, and zero output side effects.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};
use pdfukei::clean::super_res::SuperResBackend;
use pdfukei::clean::{CleanMode, CleanOptions, DewarpMesh, NormalizedRect, PageCleanOverride};
use pdfukei::ocr::OcrOptions;
use pdfukei::speculative::{
    SPECULATIVE_MAX_BYTES, ScheduleOutcome, SpeculativeCache, SpeculativeKey, SpeculativeManager,
    SpeculativeResult, SpeculativeStatus, compute_options_digest, empty_split_report,
    ocr_model_ready_locally, run_local_speculative_stage, run_local_speculative_stage_with_backend,
    speculative_thread_count,
};
use pdfukei::splitter::{SplitOptions, split_pdf_bytes_with_cancel};

fn tiny_pdf_bytes() -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();
    for _ in 0..2 {
        let ops = vec![
            Operation::new("g", vec![Object::Real(0.1)]),
            Operation::new(
                "re",
                vec![
                    Object::Real(40.0),
                    Object::Real(100.0),
                    Object::Real(200.0),
                    Object::Real(300.0),
                ],
            ),
            Operation::new("f", vec![]),
        ];
        let content = Content { operations: ops }.encode().unwrap();
        let content_id = doc.add_object(Stream::new(dictionary! {}, content));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 400.into(), 600.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        kids.push(Object::Reference(page_id));
    }
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => 2,
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

fn dummy_result(approx_bytes: usize) -> SpeculativeResult {
    SpeculativeResult::with_approx_bytes(Document::new(), empty_split_report(), None, approx_bytes)
}

fn key_for(tag: u8) -> SpeculativeKey {
    SpeculativeKey::from_parts(
        PathBuf::from(format!("/tmp/spec-{tag}.pdf")),
        100,
        1,
        [tag; 32],
    )
}

fn multi_page_pdf(pages: usize) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();
    let ops = vec![
        Operation::new("g", vec![Object::Real(0.1)]),
        Operation::new(
            "re",
            vec![
                Object::Real(40.0),
                Object::Real(100.0),
                Object::Real(200.0),
                Object::Real(300.0),
            ],
        ),
        Operation::new("f", vec![]),
    ];
    let content = Content { operations: ops }.encode().unwrap();
    for _ in 0..pages {
        let content_id = doc.add_object(Stream::new(dictionary! {}, content.clone()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 400.into(), 600.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        kids.push(Object::Reference(page_id));
    }
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => pages as i64,
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

#[test]
fn large_document_result_stays_cached_and_joinable_beyond_64_pages() {
    let opts = SplitOptions {
        no_split: true,
        no_visual: true,
        ..Default::default()
    };
    let result =
        run_local_speculative_stage(multi_page_pdf(70), &opts, None, &AtomicBool::new(false))
            .unwrap();
    assert!(result.report.output_pages > 64);
    assert!(
        result.approx_bytes < SPECULATIVE_MAX_BYTES,
        "realistic 70-page estimate must fit cache: {}",
        result.approx_bytes
    );
    assert!(
        result.approx_bytes < 70 * 4 * 1024 * 1024,
        "estimate must not use flat 4MiB/page: {}",
        result.approx_bytes
    );

    let manager = SpeculativeManager::new();
    let key = key_for(30);
    let outcome = manager.schedule(key.clone(), move |_| Ok(result));
    assert_eq!(outcome, ScheduleOutcome::Started);
    let joined = manager
        .take_or_join(&key)
        .expect("join large speculative job")
        .expect("large result must not be evicted before join");
    assert!(joined.report.output_pages > 64);
    assert!(joined.approx_bytes < SPECULATIVE_MAX_BYTES);
}

#[test]
fn oversized_single_result_is_returned_to_inflight_joiner_without_caching() {
    let manager = Arc::new(SpeculativeManager::new());
    let key = key_for(31);
    let (started_tx, started_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let oversized = SPECULATIVE_MAX_BYTES + 1;
    assert_eq!(
        manager.schedule(key.clone(), move |_| {
            started_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            Ok(dummy_result(oversized))
        }),
        ScheduleOutcome::Started
    );
    started_rx.recv().unwrap();

    let mgr = Arc::clone(&manager);
    let join_key = key.clone();
    let (join_started_tx, join_started_rx) = mpsc::channel::<()>();
    let joiner = std::thread::spawn(move || {
        join_started_tx.send(()).unwrap();
        mgr.take_or_join(&join_key)
    });
    join_started_rx.recv().unwrap();
    std::thread::sleep(Duration::from_millis(30));
    release_tx.send(()).unwrap();

    let result = joiner
        .join()
        .unwrap()
        .expect("joined oversized job")
        .expect("oversized result must still reach joiner");
    assert_eq!(result.approx_bytes, oversized);
    assert_eq!(manager.cached_len(), 0);
    assert!(manager.cached_bytes() <= SPECULATIVE_MAX_BYTES);
    assert_eq!(manager.status(&key), SpeculativeStatus::Missing);
}

#[test]
fn key_changes_with_darken_ink_and_ink_strength() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("ink.pdf");
    std::fs::write(&input, tiny_pdf_bytes()).unwrap();
    let base = SplitOptions::default();
    let base_key = SpeculativeKey::new(&input, &base, None).unwrap();

    let mut darken = base.clone();
    darken.clean.darken_ink = true;
    let mut strength = base.clone();
    strength.clean.darken_ink = true;
    strength.clean.ink_strength = 0.9;
    let mut strength_only = base.clone();
    strength_only.clean.ink_strength = 0.9;

    for changed in [&darken, &strength, &strength_only] {
        let key = SpeculativeKey::new(&input, changed, None).unwrap();
        assert_ne!(base_key.options_digest, key.options_digest);
        assert_ne!(base_key.preview_digest, key.preview_digest);
        assert_ne!(base_key, key, "stale ink cache entries must not be reused");
    }
    let darken_key = SpeculativeKey::new(&input, &darken, None).unwrap();
    let strength_key = SpeculativeKey::new(&input, &strength, None).unwrap();
    assert_ne!(darken_key.preview_digest, strength_key.preview_digest);
}

#[test]
fn key_changes_with_protect_figures() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("protect.pdf");
    std::fs::write(&input, tiny_pdf_bytes()).unwrap();
    let mut base = SplitOptions::default();
    base.clean.darken_ink = true;
    let base_key = SpeculativeKey::new(&input, &base, None).unwrap();

    let mut off = base.clone();
    off.clean.protect_figures = false;
    let off_key = SpeculativeKey::new(&input, &off, None).unwrap();

    assert_ne!(base_key.options_digest, off_key.options_digest);
    assert_ne!(base_key.preview_digest, off_key.preview_digest);
    assert_ne!(
        base_key, off_key,
        "stale protect_figures cache entries must not be reused"
    );
}

#[test]
fn key_changes_with_top_bottom_axis_order_and_overrides() {
    use pdfukei::detector::{PageOverride, SplitAxisMode, VerticalOrder};

    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("tb.pdf");
    std::fs::write(&input, tiny_pdf_bytes()).unwrap();
    let base = SplitOptions::default();
    let base_key = SpeculativeKey::new(&input, &base, None).unwrap();

    let mut axis = base.clone();
    axis.split_axis = SplitAxisMode::TopBottom;
    let mut order = base.clone();
    order.vertical_order = VerticalOrder::BottomToTop;
    let overrides = [
        PageOverride::ForceSplitTopBottom,
        PageOverride::ForceTopOnly,
        PageOverride::ForceBottomOnly,
    ]
    .map(|ov| {
        let mut o = base.clone();
        o.page_overrides.insert(1, ov);
        o
    });

    for changed in [axis, order].iter().chain(overrides.iter()) {
        let key = SpeculativeKey::new(&input, changed, None).unwrap();
        assert_ne!(base_key.options_digest, key.options_digest);
        assert_ne!(base_key.preview_digest, key.preview_digest);
        assert_ne!(base_key, key, "stale cache entries must not be reused");
    }
}

#[test]
fn key_changes_with_options_page_overrides_and_mtime() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("exam.pdf");
    std::fs::write(&input, tiny_pdf_bytes()).unwrap();
    let opts = SplitOptions::default();
    let k1 = SpeculativeKey::new(&input, &opts, None).unwrap();
    let k2 = SpeculativeKey::new(&input, &opts, None).unwrap();
    assert_eq!(k1, k2);

    // Option change (ratio) changes the digest.
    let mut opts_ratio = opts.clone();
    opts_ratio.ratio = 1.5;
    let k_ratio = SpeculativeKey::new(&input, &opts_ratio, None).unwrap();
    assert_ne!(k1.options_digest, k_ratio.options_digest);

    // Clean options change.
    let mut opts_clean = opts.clone();
    opts_clean.clean.whiten = true;
    let k_clean = SpeculativeKey::new(&input, &opts_clean, None).unwrap();
    assert_ne!(k1.options_digest, k_clean.options_digest);

    // Per-output-page override change.
    let mut opts_box = opts.clone();
    opts_box.clean.page_overrides.insert(
        1,
        PageCleanOverride {
            content_box: Some(NormalizedRect {
                x0: 0.1,
                y0: 0.1,
                x1: 0.9,
                y1: 0.9,
            }),
            ..Default::default()
        },
    );
    let k_box = SpeculativeKey::new(&input, &opts_box, None).unwrap();
    assert_ne!(k1.options_digest, k_box.options_digest);

    // Splitter page override change.
    let mut opts_ov = opts.clone();
    opts_ov
        .page_overrides
        .insert(1, pdfukei::detector::PageOverride::ForceSplit);
    let k_ov = SpeculativeKey::new(&input, &opts_ov, None).unwrap();
    assert_ne!(k1.options_digest, k_ov.options_digest);

    // OCR options change the digest.
    let ocr = OcrOptions {
        engine: "pp-ocrv6".to_string(),
        model: Some("small".to_string()),
        ..Default::default()
    };
    let k_ocr = SpeculativeKey::new(&input, &opts, Some(&ocr)).unwrap();
    assert_ne!(k1.options_digest, k_ocr.options_digest);
    let ocr_other = OcrOptions {
        min_score: 0.9,
        ..ocr.clone()
    };
    let k_ocr_other = SpeculativeKey::new(&input, &opts, Some(&ocr_other)).unwrap();
    assert_ne!(k_ocr.options_digest, k_ocr_other.options_digest);

    // mtime change invalidates the key.
    let file = std::fs::File::options().write(true).open(&input).unwrap();
    file.set_modified(std::time::SystemTime::now() + Duration::from_secs(10))
        .unwrap();
    let k_mtime = SpeculativeKey::new(&input, &opts, None).unwrap();
    assert_ne!(k1.modified_ns, k_mtime.modified_ns);
    assert_ne!(k1, k_mtime);

    // `output_dir` and `force` are not content-affecting SplitOptions inputs;
    // the digest excludes them (the API only accepts options/OCR).
    let digest_same = compute_options_digest(&opts, None);
    assert_eq!(k1.options_digest, digest_same);
}

#[test]
fn cache_enforces_two_entry_and_256mb_lru_limits() {
    let mut cache = SpeculativeCache::new(2, 256 * 1024 * 1024);
    cache.insert(key_for(1), dummy_result(10 * 1024 * 1024));
    cache.insert(key_for(2), dummy_result(10 * 1024 * 1024));
    assert_eq!(cache.len(), 2);
    assert!(cache.contains(&key_for(1)) && cache.contains(&key_for(2)));

    // Third entry evicts the oldest (key 1).
    cache.insert(key_for(3), dummy_result(10 * 1024 * 1024));
    assert_eq!(cache.len(), 2);
    assert!(!cache.contains(&key_for(1)));
    assert!(cache.contains(&key_for(2)) && cache.contains(&key_for(3)));

    // Byte cap (256MB) evicts oldest until total fits.
    let mut big = SpeculativeCache::new(2, 256 * 1024 * 1024);
    big.insert(key_for(4), dummy_result(200 * 1024 * 1024));
    big.insert(key_for(5), dummy_result(200 * 1024 * 1024));
    assert_eq!(big.len(), 1);
    assert!(big.total_bytes() <= 256 * 1024 * 1024);
    assert!(!big.contains(&key_for(4)) && big.contains(&key_for(5)));

    // Removing a cached entry returns it once, then misses.
    let taken = cache.take(&key_for(3)).expect("cached result");
    assert_eq!(taken.approx_bytes, 10 * 1024 * 1024);
    assert!(cache.take(&key_for(3)).is_none());

    // Cancelling/removing a file drops its cached entries by path.
    let p = PathBuf::from("/tmp/spec-9.pdf");
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real.pdf");
    std::fs::write(&real, b"x").unwrap();
    let real_key = SpeculativeKey::new(&real, &SplitOptions::default(), None).unwrap();
    cache.insert(real_key.clone(), dummy_result(1024));
    assert_eq!(cache.remove_by_canonical_path(real_key.canonical_path()), 1);
    assert!(!cache.contains(&real_key));
    let _ = p;
}

#[test]
fn manager_joins_running_job_without_duplicate_compute_and_reuses_cache() {
    let manager = Arc::new(SpeculativeManager::new());
    let key = key_for(10);
    let compute_count = Arc::new(AtomicUsize::new(0));
    let (started_tx, started_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();

    let count = Arc::clone(&compute_count);
    let outcome = manager.schedule(key.clone(), move |_cancel| {
        count.fetch_add(1, Ordering::SeqCst);
        started_tx.send(()).unwrap();
        release_rx.recv().unwrap();
        Ok(dummy_result(4096))
    });
    assert_eq!(outcome, ScheduleOutcome::Started);
    started_rx.recv().unwrap();
    assert_eq!(manager.status(&key), SpeculativeStatus::Running);

    // Re-scheduling the same key while running is deduplicated.
    assert_eq!(
        manager.schedule(key.clone(), |_| Ok(dummy_result(1))),
        ScheduleOutcome::AlreadyRunning
    );

    // Join from another thread while the job is still running.
    let mgr = Arc::clone(&manager);
    let join_key = key.clone();
    let (join_started_tx, join_started_rx) = mpsc::channel::<()>();
    let joiner = std::thread::spawn(move || {
        join_started_tx.send(()).unwrap();
        mgr.take_or_join(&join_key)
    });
    join_started_rx.recv().unwrap();
    std::thread::sleep(Duration::from_millis(30));
    release_tx.send(()).unwrap();
    let joined = joiner.join().unwrap().expect("joined result");
    let result = joined.expect("successful result");
    assert_eq!(result.approx_bytes, 4096);
    assert_eq!(compute_count.load(Ordering::SeqCst), 1);

    // Cached path: schedule same key reports cached and does not recompute.
    let cache_key = key_for(11);
    let count2 = Arc::clone(&compute_count);
    assert_eq!(
        manager.schedule(cache_key.clone(), move |_| {
            count2.fetch_add(1, Ordering::SeqCst);
            Ok(dummy_result(2048))
        }),
        ScheduleOutcome::Started
    );
    // Wait for completion.
    for _ in 0..200 {
        if manager.status(&cache_key) == SpeculativeStatus::Ready {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(manager.status(&cache_key), SpeculativeStatus::Ready);
    assert_eq!(compute_count.load(Ordering::SeqCst), 2);
    assert_eq!(
        manager.schedule(cache_key.clone(), |_| Ok(dummy_result(1))),
        ScheduleOutcome::AlreadyCached
    );
    let ready = manager.take_or_join(&cache_key).unwrap().unwrap();
    assert_eq!(ready.approx_bytes, 2048);
    assert_eq!(compute_count.load(Ordering::SeqCst), 2);
    assert!(manager.take_or_join(&cache_key).is_none());
}

#[test]
fn manager_cancel_stops_running_job_and_removes_cached_entry() {
    let manager = Arc::new(SpeculativeManager::new());
    let key = key_for(20);
    let (started_tx, started_rx) = mpsc::channel::<()>();
    let outcome = manager.schedule(key.clone(), move |cancel| {
        started_tx.send(()).unwrap();
        while !cancel.load(Ordering::Relaxed) {
            std::thread::yield_now();
        }
        Err(pdfukei::PdfukeiError::CleanCancelled)
    });
    assert_eq!(outcome, ScheduleOutcome::Started);
    started_rx.recv().unwrap();
    // Join while the job is still running so cancellation cannot race with
    // the worker removing its running-map entry before take_or_join starts.
    let mgr = Arc::clone(&manager);
    let join_key = key.clone();
    let (join_started_tx, join_started_rx) = mpsc::channel::<()>();
    let joiner = std::thread::spawn(move || {
        join_started_tx.send(()).unwrap();
        mgr.take_or_join(&join_key)
    });
    join_started_rx.recv().unwrap();
    std::thread::sleep(Duration::from_millis(30));
    assert!(manager.cancel(&key));
    let joined = joiner.join().unwrap().expect("join cancelled job");
    assert!(matches!(joined, Err(pdfukei::PdfukeiError::CleanCancelled)));
    assert_eq!(manager.cached_len(), 0);

    // Cancellation also removes an already-ready cache entry immediately.
    let cached_key = key_for(21);
    manager.insert_cached(cached_key.clone(), dummy_result(1024));
    assert_eq!(manager.status(&cached_key), SpeculativeStatus::Ready);
    assert!(manager.cancel(&cached_key));
    assert_eq!(manager.status(&cached_key), SpeculativeStatus::Missing);
    assert_eq!(manager.cached_len(), 0);

    // Removing a file from the queue drops its cached entries and cancels jobs.
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("queue.pdf");
    std::fs::write(&input, tiny_pdf_bytes()).unwrap();
    let file_key = SpeculativeKey::new(&input, &SplitOptions::default(), None).unwrap();
    manager.insert_cached(file_key.clone(), dummy_result(1024));
    manager.cancel_and_remove_file(&input);
    assert_eq!(manager.status(&file_key), SpeculativeStatus::Missing);

    manager.insert_cached(key_for(22), dummy_result(1024));
    manager.cancel_all_and_clear();
    assert_eq!(manager.cached_len(), 0);
}

#[test]
fn scheduling_a_new_key_for_same_file_cancels_the_old_job() {
    let manager = Arc::new(SpeculativeManager::new());
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("change.pdf");
    std::fs::write(&input, tiny_pdf_bytes()).unwrap();
    let opts = SplitOptions::default();
    let mut opts_changed = opts.clone();
    opts_changed.clean.whiten = true;
    let old_key = SpeculativeKey::new(&input, &opts, None).unwrap();
    let new_key = SpeculativeKey::new(&input, &opts_changed, None).unwrap();
    assert_ne!(old_key, new_key);

    let old_saw_cancel = Arc::new(AtomicBool::new(false));
    let (started_tx, started_rx) = mpsc::channel::<()>();
    let saw = Arc::clone(&old_saw_cancel);
    manager.schedule(old_key.clone(), move |cancel| {
        started_tx.send(()).unwrap();
        while !cancel.load(Ordering::Relaxed) {
            std::thread::yield_now();
        }
        saw.store(true, Ordering::SeqCst);
        Err(pdfukei::PdfukeiError::CleanCancelled)
    });
    started_rx.recv().unwrap();

    assert_eq!(
        manager.schedule(new_key.clone(), |_| Ok(dummy_result(2048))),
        ScheduleOutcome::Started
    );
    for _ in 0..200 {
        if old_saw_cancel.load(Ordering::SeqCst)
            && manager.status(&new_key) == SpeculativeStatus::Ready
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        old_saw_cancel.load(Ordering::SeqCst),
        "old job must be cancelled"
    );
    let ready = manager.take_or_join(&new_key).unwrap().unwrap();
    assert_eq!(ready.approx_bytes, 2048);
}

#[test]
fn rescheduling_a_cancelled_key_a_after_b_starts_a_fresh_job() {
    let manager = Arc::new(SpeculativeManager::new());
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("aba.pdf");
    std::fs::write(&input, tiny_pdf_bytes()).unwrap();
    let opts_a = SplitOptions::default();
    let mut opts_b = opts_a.clone();
    opts_b.clean.whiten = true;
    let key_a = SpeculativeKey::new(&input, &opts_a, None).unwrap();
    let key_b = SpeculativeKey::new(&input, &opts_b, None).unwrap();

    let (started_tx, started_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let (done_tx, done_rx) = mpsc::channel::<()>();
    assert_eq!(
        manager.schedule(key_a.clone(), move |cancel| {
            started_tx.send(()).unwrap();
            while !cancel.load(Ordering::Relaxed) {
                std::thread::yield_now();
            }
            release_rx.recv().unwrap();
            done_tx.send(()).unwrap();
            Ok(dummy_result(111))
        }),
        ScheduleOutcome::Started
    );
    started_rx.recv().unwrap();

    assert_eq!(
        manager.schedule(key_b.clone(), |_| Ok(dummy_result(333))),
        ScheduleOutcome::Started
    );
    // A was superseded by B; rescheduling A must not return AlreadyRunning.
    assert_eq!(
        manager.schedule(key_a.clone(), |_| Ok(dummy_result(222))),
        ScheduleOutcome::Started
    );
    release_tx.send(()).unwrap();
    done_rx.recv().unwrap();
    std::thread::sleep(Duration::from_millis(50));

    let joined = manager
        .take_or_join(&key_a)
        .expect("join fresh A")
        .expect("fresh A result");
    assert_eq!(
        joined.approx_bytes, 222,
        "old cancelled A must not overwrite fresh A"
    );
}

#[test]
fn cancelled_old_job_result_does_not_pollute_cache() {
    let manager = Arc::new(SpeculativeManager::new());
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("pollute.pdf");
    std::fs::write(&input, tiny_pdf_bytes()).unwrap();
    let opts_a = SplitOptions::default();
    let mut opts_b = opts_a.clone();
    opts_b.clean.whiten = true;
    let key_a = SpeculativeKey::new(&input, &opts_a, None).unwrap();
    let key_b = SpeculativeKey::new(&input, &opts_b, None).unwrap();

    let (started_tx, started_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let (done_tx, done_rx) = mpsc::channel::<()>();
    assert_eq!(
        manager.schedule(key_a.clone(), move |cancel| {
            started_tx.send(()).unwrap();
            while !cancel.load(Ordering::Relaxed) {
                std::thread::yield_now();
            }
            release_rx.recv().unwrap();
            done_tx.send(()).unwrap();
            Ok(dummy_result(111))
        }),
        ScheduleOutcome::Started
    );
    started_rx.recv().unwrap();
    assert_eq!(
        manager.schedule(key_b.clone(), |_| Ok(dummy_result(333))),
        ScheduleOutcome::Started
    );
    release_tx.send(()).unwrap();
    done_rx.recv().unwrap();
    std::thread::sleep(Duration::from_millis(50));
    assert!(
        manager.take_or_join(&key_a).is_none(),
        "cancelled old A result must not be cached"
    );
}

#[test]
fn panicking_speculative_job_fails_join_without_hanging_and_allows_next_job() {
    let manager = Arc::new(SpeculativeManager::new());
    let key = key_for(40);
    let (started_tx, started_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    assert_eq!(
        manager.schedule(key.clone(), move |_| {
            started_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            panic!("intentional speculative panic");
        }),
        ScheduleOutcome::Started
    );
    started_rx.recv().unwrap();

    let mgr = Arc::clone(&manager);
    let join_key = key.clone();
    let (join_started_tx, join_started_rx) = mpsc::channel::<()>();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        join_started_tx.send(()).unwrap();
        tx.send(mgr.take_or_join(&join_key)).unwrap();
    });
    join_started_rx.recv().unwrap();
    std::thread::sleep(Duration::from_millis(100));
    release_tx.send(()).unwrap();
    let joined = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("join must wake after job panic")
        .expect("join handle")
        .expect_err("panicking job must return Speculative error");
    assert!(
        format!("{joined}").contains("panicked"),
        "unexpected panic error: {joined}"
    );
    assert_eq!(manager.status(&key), SpeculativeStatus::Missing);

    // The same key can be scheduled again and completes successfully.
    assert_eq!(
        manager.schedule(key.clone(), |_| Ok(dummy_result(444))),
        ScheduleOutcome::Started
    );
    let result = manager
        .take_or_join(&key)
        .expect("join retry")
        .expect("retry result");
    assert_eq!(result.approx_bytes, 444);
}

#[test]
fn pool_thread_count_is_half_cores_minimum_one() {
    let expected = (std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        / 2)
    .max(1);
    assert_eq!(speculative_thread_count(), expected);
    assert_eq!(SpeculativeManager::new().thread_count(), expected);
}

#[test]
fn split_and_clean_cancellation_return_clean_cancelled() {
    let raw = tiny_pdf_bytes();
    let cancel = AtomicBool::new(true);
    let mut opts = SplitOptions::default();
    opts.clean.whiten = true;
    opts.clean.mode = CleanMode::Mono;
    let err = split_pdf_bytes_with_cancel(raw.clone(), &opts, Some(&cancel)).unwrap_err();
    assert!(matches!(err, pdfukei::PdfukeiError::CleanCancelled));

    // Non-cancelled path succeeds with the same signature.
    let cancel_ok = AtomicBool::new(false);
    let (doc, report) =
        split_pdf_bytes_with_cancel(raw, &opts, Some(&cancel_ok)).expect("split succeeds");
    assert_eq!(doc.get_pages().len(), report.output_pages);
}

#[test]
fn local_speculative_stage_never_writes_to_output_dir_and_skips_missing_models() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("scan.pdf");
    let raw = tiny_pdf_bytes();
    std::fs::write(&input, &raw).unwrap();
    let entries_before: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();

    let opts = SplitOptions {
        clean: CleanOptions {
            whiten: true,
            dpi: 72.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let ocr = OcrOptions {
        engine: "orono-tiny".to_string(),
        model_dir: Some(dir.path().join("missing-models")),
        ..Default::default()
    };
    assert!(!ocr_model_ready_locally(&ocr));
    let bogus = OcrOptions {
        engine: "pp-ocrv6".to_string(),
        model: Some("bogus".to_string()),
        ..Default::default()
    };
    assert!(!ocr_model_ready_locally(&bogus));

    let manager = Arc::new(SpeculativeManager::new());
    let key = SpeculativeKey::new(&input, &opts, Some(&ocr)).unwrap();
    let opts_task = opts.clone();
    let ocr_task = ocr.clone();
    let outcome = manager.schedule(key.clone(), move |cancel| {
        run_local_speculative_stage(raw_key_bytes(), &opts_task, Some(&ocr_task), cancel)
    });
    // The closure reads bytes from memory (never writes files).
    assert_eq!(outcome, ScheduleOutcome::Started);
    let result = manager
        .take_or_join(&key)
        .expect("join")
        .expect("local stage result");
    assert!(
        result.ocr.is_none(),
        "missing model must skip OCR without download"
    );
    assert!(result.report.output_pages > 0);

    let entries_after: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(
        entries_before, entries_after,
        "no side-effect files allowed"
    );
}

#[test]
fn local_speculative_stage_with_injected_super_res_backend_uses_local_only() {
    struct MockSuperRes {
        calls: AtomicUsize,
    }

    impl SuperResBackend for MockSuperRes {
        fn upscale_2x_rgb(
            &self,
            rgb: &[u8],
            width: usize,
            height: usize,
            _protect_figures: bool,
        ) -> pdfukei::Result<(Vec<u8>, usize, usize)> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            let out_w = width * 2;
            let out_h = height * 2;
            let mut out = vec![0u8; out_w * out_h * 3];
            for y in 0..height {
                for x in 0..width {
                    let src = (y * width + x) * 3;
                    let px = &rgb[src..src + 3];
                    for dy in 0..2 {
                        for dx in 0..2 {
                            let dst = ((y * 2 + dy) * out_w + (x * 2 + dx)) * 3;
                            out[dst..dst + 3].copy_from_slice(px);
                        }
                    }
                }
            }
            Ok((out, out_w, out_h))
        }
    }

    let mut opts = SplitOptions {
        no_visual: true,
        clean: CleanOptions {
            super_res: true,
            dpi: 72.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mock = MockSuperRes {
        calls: AtomicUsize::new(0),
    };
    let result = run_local_speculative_stage_with_backend(
        tiny_pdf_bytes(),
        &opts,
        None,
        Some(&mock),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(mock.calls.load(Ordering::Relaxed), 2);
    assert_eq!(result.report.output_pages, 2);
    assert!(
        result
            .report
            .clean
            .as_ref()
            .expect("clean report")
            .summary
            .pages
            .iter()
            .all(|page| page.output_page_number <= 2)
    );

    // A local-only resolution with an explicit missing model never falls back to network.
    opts.clean.super_res_model_dir = Some(PathBuf::from("/nonexistent/spec-sr-model"));
    let err = run_local_speculative_stage_with_backend(
        tiny_pdf_bytes(),
        &opts,
        None,
        None,
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(
        matches!(err, pdfukei::PdfukeiError::SuperResModel(_)),
        "{err:?}"
    );
}

fn raw_key_bytes() -> Vec<u8> {
    tiny_pdf_bytes()
}

#[test]
fn preview_lookup_reuses_ocr_enabled_result_without_consuming_cache() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("ocr-preview.pdf");
    std::fs::write(&input, tiny_pdf_bytes()).unwrap();
    let opts = SplitOptions::default();
    let mut opts_changed = opts.clone();
    opts_changed.clean.whiten = true;
    let ocr = OcrOptions {
        engine: "orono-tiny".to_string(),
        ..Default::default()
    };
    let key_ocr = SpeculativeKey::new(&input, &opts, Some(&ocr)).unwrap();
    let key_preview = SpeculativeKey::new(&input, &opts, None).unwrap();
    assert_eq!(key_ocr.preview_digest, key_preview.preview_digest);
    assert_ne!(key_ocr.options_digest, key_preview.options_digest);
    assert_eq!(
        key_ocr.preview_digest,
        pdfukei::speculative::compute_preview_digest(&opts)
    );

    let result =
        run_local_speculative_stage(tiny_pdf_bytes(), &opts, None, &AtomicBool::new(false))
            .unwrap();
    let manager = SpeculativeManager::new();
    manager.insert_cached(key_ocr.clone(), result);

    let preview = manager
        .render_cached_preview(&key_preview, 1, 480.0)
        .expect("OCR-enabled cache hit via OCR-independent preview key")
        .expect("renders png");
    assert!(preview.png_bytes.starts_with(&[0x89, b'P', b'N', b'G']));
    assert_eq!(manager.status(&key_ocr), SpeculativeStatus::Ready);

    // Split/clean option changes invalidate the preview lookup.
    let key_changed = SpeculativeKey::new(&input, &opts_changed, None).unwrap();
    assert_ne!(key_changed.preview_digest, key_preview.preview_digest);
    assert!(
        manager
            .render_cached_preview(&key_changed, 1, 480.0)
            .is_none()
    );

    // File mtime changes invalidate the preview lookup too.
    let file = std::fs::File::options().write(true).open(&input).unwrap();
    file.set_modified(std::time::SystemTime::now() + Duration::from_secs(10))
        .unwrap();
    let key_mtime = SpeculativeKey::new(&input, &opts, None).unwrap();
    assert_ne!(key_mtime.modified_ns, key_preview.modified_ns);
    assert!(
        manager
            .render_cached_preview(&key_mtime, 1, 480.0)
            .is_none()
    );
}

#[test]
fn manager_renders_cached_preview_without_recomputing() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("preview.pdf");
    std::fs::write(&input, tiny_pdf_bytes()).unwrap();
    let opts = SplitOptions::default();
    let key = SpeculativeKey::new(&input, &opts, None).unwrap();
    let result =
        run_local_speculative_stage(tiny_pdf_bytes(), &opts, None, &AtomicBool::new(false))
            .unwrap();
    let manager = SpeculativeManager::new();
    manager.insert_cached(key.clone(), result);
    let preview = manager
        .render_cached_preview(&key, 1, 480.0)
        .expect("cached preview")
        .expect("renders png");
    assert!(preview.png_bytes.starts_with(&[0x89, b'P', b'N', b'G']));
    assert!(manager.status(&key) == SpeculativeStatus::Ready);

    // Zero page must be rejected as an error, never panic (debug underflow)
    // and without consuming/reordering the cache.
    let zero = manager
        .render_cached_preview(&key, 0, 480.0)
        .expect("cache hit path returns error result");
    assert!(matches!(
        zero,
        Err(pdfukei::PdfukeiError::ZeroPageNumber {
            flag: "output_page_number"
        })
    ));
    assert!(manager.status(&key) == SpeculativeStatus::Ready);
}

#[test]
fn dewarp_changes_invalidate_speculative_fingerprint_and_cancel_old_job() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("dewarp.pdf");
    std::fs::write(&input, tiny_pdf_bytes()).unwrap();
    let base = SplitOptions::default();
    let key_base = SpeculativeKey::new(&input, &base, None).unwrap();

    // Enabling automatic dewarping changes both digests.
    let mut opts_auto = base.clone();
    opts_auto.clean.dewarp = true;
    let key_auto = SpeculativeKey::new(&input, &opts_auto, None).unwrap();
    assert_ne!(key_base.preview_digest, key_auto.preview_digest);
    assert_ne!(key_base.options_digest, key_auto.options_digest);

    // A manual mesh (and its depth) is part of the fingerprint too.
    let with_mesh = |mesh: DewarpMesh| {
        let mut opts = opts_auto.clone();
        opts.clean.page_overrides.insert(
            1,
            PageCleanOverride {
                dewarp_mesh: Some(mesh),
                ..Default::default()
            },
        );
        opts
    };
    let mesh_a = DewarpMesh::identity();
    let mut mesh_b = mesh_a.clone();
    mesh_b.depth_perception = 3.0;
    let key_mesh_a = SpeculativeKey::new(&input, &with_mesh(mesh_a), None).unwrap();
    let key_mesh_b = SpeculativeKey::new(&input, &with_mesh(mesh_b), None).unwrap();
    assert_ne!(key_mesh_a.preview_digest, key_mesh_b.preview_digest);

    // Scheduling the new dewarp key cooperatively cancels the old in-flight job.
    let manager = Arc::new(SpeculativeManager::new());
    let saw_cancel = Arc::new(AtomicBool::new(false));
    let (started_tx, started_rx) = mpsc::channel::<()>();
    let saw = Arc::clone(&saw_cancel);
    assert_eq!(
        manager.schedule(key_base.clone(), move |cancel| {
            started_tx.send(()).unwrap();
            while !cancel.load(Ordering::Relaxed) {
                std::thread::yield_now();
            }
            saw.store(true, Ordering::SeqCst);
            Err(pdfukei::PdfukeiError::CleanCancelled)
        }),
        ScheduleOutcome::Started
    );
    started_rx.recv().unwrap();
    assert_eq!(
        manager.schedule(key_auto.clone(), |_| Ok(dummy_result(2048))),
        ScheduleOutcome::Started
    );
    for _ in 0..200 {
        if saw_cancel.load(Ordering::SeqCst) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        saw_cancel.load(Ordering::SeqCst),
        "old dewarp-off job must be cancelled"
    );
    let ready = manager.take_or_join(&key_auto).unwrap().unwrap();
    assert_eq!(ready.approx_bytes, 2048);
}
