use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use docforge_core::{
    compare_documents, compare_page_images, digitize_path_with_progress, load_raster_page,
    page_count, render_page, write_docx, write_epub, write_searchable_pdf, ComparisonReport,
    PageComparison, COMPARE_PAGE_RENDER_WIDTH,
};
use image::DynamicImage;
use serde_json::{json, Value};
use tokio::task;

use crate::api::filename_title;
use crate::state::{now_ms, random_id, AppState, DocumentRecord, JobFile, JobRecord, UploadRecord};

const EXTERNAL_TOOL_TIMEOUT: Duration = Duration::from_secs(120);
const PAGE_LIMIT: usize = 300;

pub(crate) enum JobTask {
    Convert {
        document_id: String,
        target: String,
    },
    Digitize {
        upload_id: String,
        language: String,
        dpi: u16,
    },
    Compare {
        a_id: String,
        b_id: String,
        pages: bool,
    },
}

pub(crate) async fn enqueue(state: AppState, task: JobTask) -> std::io::Result<JobRecord> {
    let id = random_id()?;
    let now = now_ms();
    let (kind, input) = match &task {
        JobTask::Convert {
            document_id,
            target,
        } => (
            "convert",
            json!({ "documentId": document_id, "target": target }),
        ),
        JobTask::Digitize {
            upload_id,
            language,
            dpi,
        } => (
            "digitize",
            json!({ "uploadId": upload_id, "language": language, "dpi": dpi }),
        ),
        JobTask::Compare { a_id, b_id, pages } => (
            "compare",
            json!({ "aId": a_id, "bId": b_id, "pages": pages }),
        ),
    };
    let job = JobRecord {
        id: id.clone(),
        kind: kind.to_string(),
        status: "queued".to_string(),
        stage: "queued".to_string(),
        progress: 0,
        done: Some(0),
        total: None,
        created_at: now,
        updated_at: now,
        input,
        output: None,
        files: Vec::new(),
        error: None,
    };
    state.create_job(job.clone()).await?;
    tokio::spawn(async move {
        if let Err(error) = run_job(state.clone(), id.clone(), task).await {
            mark_job_failed(&state, &id, &error).await;
        }
    });
    Ok(job)
}

async fn mark_job_failed(state: &AppState, id: &str, error: &str) {
    let cancelled = state.job_cancel_requested(id).await;
    let message = if cancelled {
        "Job cancelled by user".to_string()
    } else {
        error.chars().take(2000).collect::<String>()
    };
    let _ = state
        .update_job(id, |job| {
            if matches!(job.status.as_str(), "done" | "failed") {
                return;
            }
            job.status = "failed".to_string();
            job.stage = if cancelled {
                "cancelled".to_string()
            } else {
                "failed".to_string()
            };
            job.progress = 100;
            job.done = job.total;
            job.error = Some(message);
        })
        .await;
}

async fn run_job(state: AppState, id: String, task: JobTask) -> Result<(), String> {
    update_stage(&state, &id, "running", "starting", 2).await?;
    match task {
        JobTask::Convert {
            document_id,
            target,
        } => run_convert(state, id, document_id, target).await,
        JobTask::Digitize {
            upload_id,
            language,
            dpi,
        } => run_digitize(state, id, upload_id, language, dpi).await,
        JobTask::Compare { a_id, b_id, pages } => run_compare(state, id, a_id, b_id, pages).await,
    }
}

async fn update_stage(
    state: &AppState,
    id: &str,
    status: &str,
    stage: &str,
    progress: u8,
) -> Result<(), String> {
    if state.job_cancel_requested(id).await {
        return Err("job cancelled".to_string());
    }
    state
        .update_job(id, |job| {
            if matches!(job.status.as_str(), "done" | "failed") {
                return;
            }
            job.status = status.to_string();
            job.stage = stage.to_string();
            job.progress = progress.min(100);
        })
        .await
        .map(|_| ())
        .map_err(|error| error.to_string())
}

async fn run_convert(
    state: AppState,
    job_id: String,
    document_id: String,
    target: String,
) -> Result<(), String> {
    update_stage(&state, &job_id, "running", "reading document", 15).await?;
    let document = state
        .document(&document_id)
        .await
        .ok_or_else(|| "document not found".to_string())?;
    update_stage(&state, &job_id, "running", "building export", 35).await?;
    let work_dir = state
        .inner
        .store
        .job_dir(&job_id)
        .map_err(|error| error.to_string())?
        .join("work");
    let generated = task::spawn_blocking(move || generate_export(&document, &target, &work_dir))
        .await
        .map_err(|error| format!("export worker failed: {error}"))??;

    update_stage(&state, &job_id, "running", "saving export", 85).await?;
    let file = store_output(
        &state,
        &job_id,
        &generated.name,
        generated.bytes,
        &generated.mime,
    )?;
    let output = json!({ "files": [file] });
    finish_job(&state, &job_id, vec![file], output).await
}

struct GeneratedFile {
    name: String,
    bytes: Vec<u8>,
    mime: String,
}

fn generate_export(
    document: &DocumentRecord,
    target: &str,
    work_dir: &Path,
) -> Result<GeneratedFile, String> {
    let slug = slug(&document.title);
    match target {
        "docx" => write_docx(&document.spec)
            .map(|bytes| GeneratedFile {
                name: format!("{slug}.docx"),
                bytes,
                mime: "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
                    .to_string(),
            })
            .map_err(|error| error.to_string()),
        "epub" => write_epub(&document.spec)
            .map(|bytes| GeneratedFile {
                name: format!("{slug}.epub"),
                bytes,
                mime: "application/epub+zip".to_string(),
            })
            .map_err(|error| error.to_string()),
        "pdf_scan" => {
            let mut spec = document.spec.clone();
            fs::create_dir_all(work_dir).map_err(|e| e.to_string())?;
            for (index, page) in spec.pages.iter_mut().enumerate() {
                if page.image.is_none() {
                    let source = spec
                        .meta
                        .source_path
                        .as_ref()
                        .filter(|_| document.kind == "pdf")
                        .ok_or("No source scan for this page")?;
                    let raster = render_page(
                        Path::new(source),
                        page.source_page_index.unwrap_or(index),
                        1800,
                    )
                    .map_err(|e| e.to_string())?;
                    let path = work_dir.join(format!("source-{index}.png"));
                    raster.save(&path).map_err(|e| e.to_string())?;
                    page.image = Some(docforge_core::ImageRef::new(
                        path.to_string_lossy(),
                        raster.width(),
                        raster.height(),
                    ));
                }
            }
            let bytes = write_searchable_pdf(&spec).map_err(|e| e.to_string())?;
            Ok(GeneratedFile {
                name: format!("{slug}-scan.pdf"),
                bytes,
                mime: "application/pdf".to_string(),
            })
        }
        "pdf" => {
            let docx = write_docx(&document.spec).map_err(|error| error.to_string())?;
            let bytes = convert_docx_to_pdf(&docx, work_dir)?;
            Ok(GeneratedFile {
                name: format!("{slug}.pdf"),
                bytes,
                mime: "application/pdf".to_string(),
            })
        }
        _ => Err(format!("unsupported conversion target: {target}")),
    }
}

async fn run_digitize(
    state: AppState,
    job_id: String,
    upload_id: String,
    language: String,
    dpi: u16,
) -> Result<(), String> {
    update_stage(&state, &job_id, "running", "loading scan", 10).await?;
    let upload = state
        .upload(&upload_id)
        .await
        .ok_or_else(|| "upload not found".to_string())?;
    let source = state
        .inner
        .store
        .upload_file(&upload)
        .map_err(|error| error.to_string())?;
    let assets_work = state
        .inner
        .store
        .job_dir(&job_id)
        .map_err(|error| error.to_string())?
        .join("work");
    update_stage(&state, &job_id, "running", "OCR", 25).await?;
    let cancel_flag = state
        .job_cancel_flag(&job_id)
        .await
        .ok_or_else(|| "job cancellation state is unavailable".to_string())?;

    let source_for_worker = source.clone();
    let assets_for_worker = assets_work.clone();
    let language_for_worker = language.clone();
    let title_for_worker = filename_title(&upload.name);
    let cancel_for_worker = cancel_flag.clone();
    let cancel_for_engine = cancel_flag.clone();
    let (progress_tx, mut progress_rx) = tokio::sync::mpsc::unbounded_channel::<(usize, usize)>();
    let progress_state = state.clone();
    let progress_job_id = job_id.clone();
    let progress_cancel = cancel_flag.clone();
    let progress_updater = tokio::spawn(async move {
        while let Some((done, total)) = progress_rx.recv().await {
            if progress_cancel.load(Ordering::Acquire) {
                continue;
            }
            let state = progress_state.clone();
            let job_id = progress_job_id.clone();
            let _ = state
                .update_job(&job_id, |job| {
                    if matches!(job.status.as_str(), "done" | "failed") || job.stage == "cancelling"
                    {
                        return;
                    }
                    job.status = "running".to_string();
                    job.stage = "OCR".to_string();
                    job.done = Some(done as u64);
                    job.total = Some(total as u64);
                    let fraction = if total == 0 {
                        1.0
                    } else {
                        done as f32 / total as f32
                    };
                    job.progress = (25.0 + fraction * 50.0).round().clamp(25.0, 75.0) as u8;
                })
                .await;
        }
    });

    let worker_result = task::spawn_blocking(move || {
        fs::create_dir_all(&assets_for_worker).map_err(|error| error.to_string())?;
        let asset_anchor = assets_for_worker.join("digitized.pdf");
        let engine = docforge_core::ocr::configured_ocr_engine(Some(cancel_for_engine))
            .map_err(|error| error.to_string())?;
        let mut spec = digitize_path_with_progress(
            &source_for_worker,
            &asset_anchor,
            &language_for_worker,
            dpi,
            engine.as_ref(),
            move |done, total| {
                let _ = progress_tx.send((done, total));
            },
            move || cancel_for_worker.load(Ordering::Acquire),
        )
        .map_err(|error| error.to_string())?;
        spec.title = title_for_worker;
        let pdf = write_searchable_pdf(&spec).map_err(|error| error.to_string())?;
        let docx = write_docx(&spec).map_err(|error| error.to_string())?;
        Ok::<_, String>((spec, pdf, docx))
    })
    .await;
    let _ = progress_updater.await;
    let (spec, pdf_bytes, docx_bytes) =
        worker_result.map_err(|error| format!("OCR worker failed: {error}"))??;

    update_stage(
        &state,
        &job_id,
        "running",
        "saving searchable PDF and DOCX",
        80,
    )
    .await?;
    let base = slug(&spec.title);
    let pdf_name = format!("{base}-searchable.pdf");
    let docx_name = format!("{base}.docx");
    let pdf_file = store_output(&state, &job_id, &pdf_name, pdf_bytes, "application/pdf")?;
    let docx_file = store_output(
        &state,
        &job_id,
        &docx_name,
        docx_bytes,
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    )?;

    let now = now_ms();
    let document_id = random_id().map_err(|error| error.to_string())?;
    let document = DocumentRecord {
        id: document_id.clone(),
        name: format!("{} (OCR)", upload.name),
        kind: "digitized".to_string(),
        title: spec.title.clone(),
        language: spec.language.clone(),
        created_at: now,
        updated_at: now,
        page_count: spec.page_count(),
        block_count: spec.block_count(),
        source_upload_id: Some(upload_id),
        spec,
    };
    state
        .save_document(document)
        .await
        .map_err(|error| error.to_string())?;

    let files = vec![pdf_file, docx_file];
    let output = json!({ "documentId": document_id, "files": files });
    finish_job(&state, &job_id, files, output).await
}

async fn run_compare(
    state: AppState,
    job_id: String,
    a_id: String,
    b_id: String,
    with_pages: bool,
) -> Result<(), String> {
    update_stage(&state, &job_id, "running", "loading documents", 12).await?;
    let a = state
        .document(&a_id)
        .await
        .ok_or_else(|| "document A not found".to_string())?;
    let b = state
        .document(&b_id)
        .await
        .ok_or_else(|| "document B not found".to_string())?;
    let diff = compare_documents(&a.spec, &b.spec);
    let page_comparison = if with_pages {
        update_stage(&state, &job_id, "running", "rendering pages", 45).await?;
        let upload_a = match &a.source_upload_id {
            Some(id) => state.upload(id).await,
            None => None,
        };
        let upload_b = match &b.source_upload_id {
            Some(id) => state.upload(id).await,
            None => None,
        };
        let store = state.inner.store.clone();
        let work = store
            .job_dir(&job_id)
            .map_err(|error| error.to_string())?
            .join("work");
        let a_for_worker = a.clone();
        let b_for_worker = b.clone();
        let comparison = task::spawn_blocking(move || {
            compare_document_pages(
                &a_for_worker,
                upload_a.as_ref(),
                &b_for_worker,
                upload_b.as_ref(),
                &store,
                &work,
            )
        })
        .await
        .map_err(|error| format!("page comparison worker failed: {error}"))??;
        Some(comparison)
    } else {
        None
    };

    update_stage(&state, &job_id, "running", "building reports", 75).await?;
    let report = ComparisonReport {
        a: a.name.clone(),
        b: b.name.clone(),
        diff: diff.clone(),
        pages: page_comparison
            .as_ref()
            .map(|comparison| comparison.pages.clone()),
        page_counts: page_comparison
            .as_ref()
            .map(|comparison| comparison.page_counts),
    };
    let json_bytes = report
        .to_json()
        .map_err(|error| error.to_string())?
        .into_bytes();
    let html_bytes = report.to_html().into_bytes();
    let base = format!("{}-vs-{}", slug(&a.title), slug(&b.title));
    let json_file = store_output(
        &state,
        &job_id,
        &format!("{base}.json"),
        json_bytes,
        "application/json; charset=utf-8",
    )?;
    let html_file = store_output(
        &state,
        &job_id,
        &format!("{base}.html"),
        html_bytes,
        "text/html; charset=utf-8",
    )?;
    let files = vec![json_file, html_file];
    let output = json!({
        "diff": diff,
        "pages": report.pages,
        "pageCounts": report.page_counts,
        "files": files,
    });
    finish_job(&state, &job_id, files, output).await
}

async fn finish_job(
    state: &AppState,
    id: &str,
    files: Vec<JobFile>,
    output: Value,
) -> Result<(), String> {
    if state.job_cancel_requested(id).await {
        return Err("job cancelled".to_string());
    }
    state
        .update_job(id, |job| {
            if matches!(job.status.as_str(), "done" | "failed") {
                return;
            }
            job.status = "done".to_string();
            job.stage = "done".to_string();
            job.progress = 100;
            job.done = job.total.or(Some(1));
            job.total = Some(1);
            job.files = files;
            job.output = Some(output);
            job.error = None;
        })
        .await
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn store_output(
    state: &AppState,
    job_id: &str,
    name: &str,
    bytes: Vec<u8>,
    mime: &str,
) -> Result<JobFile, String> {
    let path = state
        .inner
        .store
        .job_output_file(job_id, name)
        .map_err(|error| error.to_string())?;
    state
        .inner
        .store
        .write_bytes(&path, &bytes)
        .map_err(|error| error.to_string())?;
    Ok(JobFile {
        name: name.to_string(),
        url: format!("/api/jobs/{job_id}/download?file={name}"),
        size: bytes.len() as u64,
        content_type: mime.to_string(),
    })
}

fn compare_document_pages(
    a: &DocumentRecord,
    upload_a: Option<&UploadRecord>,
    b: &DocumentRecord,
    upload_b: Option<&UploadRecord>,
    store: &crate::state::DataStore,
    work_dir: &Path,
) -> Result<PageComparison, String> {
    let pages_a = load_document_pages(a, upload_a, store, &work_dir.join("a"))?;
    let pages_b = load_document_pages(b, upload_b, store, &work_dir.join("b"))?;
    compare_page_images(&pages_a, &pages_b).map_err(|error| error.to_string())
}

fn load_document_pages(
    document: &DocumentRecord,
    upload: Option<&UploadRecord>,
    store: &crate::state::DataStore,
    work_dir: &Path,
) -> Result<Vec<DynamicImage>, String> {
    if let Some(upload) = upload {
        let path = store
            .upload_file(upload)
            .map_err(|error| error.to_string())?;
        match upload.extension.as_str() {
            "pdf" if document.kind == "pdf" => {
                if document.spec.pages.len() > PAGE_LIMIT {
                    return Err(format!(
                        "page comparison is limited to {PAGE_LIMIT} pages per document"
                    ));
                }
                return document
                    .spec
                    .pages
                    .iter()
                    .enumerate()
                    .map(|(index, page)| {
                        (if let Some(source) = &page.image {
                            load_raster_page(Path::new(&source.path))
                        } else {
                            render_page(
                                &path,
                                page.source_page_index.unwrap_or(index),
                                COMPARE_PAGE_RENDER_WIDTH,
                            )
                            .map_err(docforge_core::CompareError::from)
                        })
                        .map(|image| {
                            docforge_core::editor::rotate_source_image(
                                image,
                                page.rotation_quarters,
                            )
                        })
                        .map_err(|error| error.to_string())
                    })
                    .collect();
            }
            "docx" => {
                fs::create_dir_all(work_dir).map_err(|error| error.to_string())?;
                let docx = write_docx(&document.spec).map_err(|error| error.to_string())?;
                let pdf = convert_docx_to_pdf(&docx, work_dir)?;
                let pdf_path = work_dir.join("rendered.pdf");
                fs::write(&pdf_path, pdf).map_err(|error| error.to_string())?;
                return render_pdf_pages(&pdf_path);
            }
            _ if document.kind != "digitized" => {
                let image = load_raster_page(&path).map_err(|error| error.to_string())?;
                let turns = document
                    .spec
                    .pages
                    .first()
                    .map_or(0, |page| page.rotation_quarters);
                return Ok(vec![docforge_core::editor::rotate_source_image(
                    image, turns,
                )]);
            }
            _ => {}
        }
    }

    let mut pages = Vec::new();
    for page in &document.spec.pages {
        let image_ref = page
            .image
            .as_ref()
            .ok_or_else(|| format!("document {} has no raster pages", document.id))?;
        let image = image::open(&image_ref.path)
            .map_err(|error| format!("could not load page image: {error}"))?;
        pages.push(docforge_core::editor::rotate_source_image(
            image,
            page.rotation_quarters,
        ));
    }
    Ok(pages)
}

fn render_pdf_pages(path: &Path) -> Result<Vec<DynamicImage>, String> {
    let count = page_count(path).map_err(|error| error.to_string())?;
    if count > PAGE_LIMIT {
        return Err(format!(
            "page comparison is limited to {PAGE_LIMIT} pages per document"
        ));
    }
    (0..count)
        .map(|index| {
            render_page(path, index, COMPARE_PAGE_RENDER_WIDTH).map_err(|error| error.to_string())
        })
        .collect()
}

fn convert_docx_to_pdf(docx_bytes: &[u8], work_dir: &Path) -> Result<Vec<u8>, String> {
    fs::create_dir_all(work_dir).map_err(|error| error.to_string())?;
    let input_dir = work_dir.join("input");
    let output_dir = work_dir.join("output");
    let profile_dir = work_dir.join("profile");
    fs::create_dir_all(&input_dir).map_err(|error| error.to_string())?;
    fs::create_dir_all(&output_dir).map_err(|error| error.to_string())?;
    fs::create_dir_all(&profile_dir).map_err(|error| error.to_string())?;
    let input = input_dir.join("document.docx");
    fs::write(&input, docx_bytes).map_err(|error| error.to_string())?;

    let profile_url = file_url(&profile_dir);
    let mut command = Command::new(docforge_core::tools::libreoffice_program());
    command
        .arg(format!("-env:UserInstallation={profile_url}"))
        .arg("--headless")
        .arg("--convert-to")
        .arg("pdf")
        .arg("--outdir")
        .arg(&output_dir)
        .arg(&input)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    run_external(&mut command, EXTERNAL_TOOL_TIMEOUT)?;

    fs::read(output_dir.join("document.pdf"))
        .map_err(|error| format!("LibreOffice did not produce a PDF output: {error}"))
}

fn run_external(command: &mut Command, timeout: Duration) -> Result<(), String> {
    let mut child = command.spawn().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            "LibreOffice is not installed; install `soffice` to export or compare PDF pages"
                .to_string()
        } else {
            format!("could not start LibreOffice: {error}")
        }
    })?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => {
                return Err(match status.code() {
                    Some(code) => format!("LibreOffice exited with status code {code}"),
                    None => "LibreOffice terminated without an exit code".to_string(),
                });
            }
            Ok(None) if started.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("LibreOffice timed out after 120 seconds".to_string());
            }
            Ok(None) => thread::sleep(Duration::from_millis(50)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("could not wait for LibreOffice: {error}"));
            }
        }
    }
}

fn file_url(path: &Path) -> String {
    let path = path.to_string_lossy().replace('\\', "/");
    let path = path
        .replace(' ', "%20")
        .replace('#', "%23")
        .replace('?', "%3F");
    if cfg!(windows) {
        format!("file:///{path}")
    } else {
        format!("file://{path}")
    }
}

fn slug(text: &str) -> String {
    let mut output = String::new();
    let mut separator = false;
    for character in text.chars() {
        if character.is_ascii_alphanumeric() {
            if separator && !output.is_empty() {
                output.push('-');
            }
            output.push(character.to_ascii_lowercase());
            separator = false;
        } else {
            separator = true;
        }
        if output.len() >= 48 {
            break;
        }
    }
    if output.is_empty() {
        "document".to_string()
    } else {
        output
    }
}
