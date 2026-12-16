//! Debug-only preview data for screenshots and visual checks. It never runs
//! in a release build. Use `NIGHT_PREVIEW=states`, `NIGHT_PREVIEW=rows:200`,
//! `NIGHT_PREVIEW=empty`, or `NIGHT_PREVIEW=quick:states` to open the popup with
//! sample rows.

use slint::{ModelRc, SharedString, VecModel};

use crate::{CategoryRow, DownloadRow};

const CATEGORIES: [(&str, &str, &str); 8] = [
    ("Documents", "doc", "Documents"),
    ("Music", "music", "Music"),
    ("Video", "video", "Video"),
    ("Images", "image", "Images"),
    ("Compressed", "archive", "Compressed"),
    ("Programs", "app", "Programs"),
    ("Games", "game", "Games"),
    ("Other", "file", "Other"),
];

struct Sample {
    name: &'static str,
    category: &'static str,
    status: &'static str,
    state: i32,
    progress: f32,
    percent: &'static str,
    meta: &'static str,
    failure: &'static str,
    stop_reason: &'static str,
    can_resume: bool,
    start_over: bool,
    can_delete: bool,
}

/// Six believable rows for the public screenshots. Two downloads are moving,
/// one is paused, one is queued and two are done. The category counts and the
/// summary are derived from these rows, so the rail, header and list agree.
const HERO: [Sample; 6] = [
    Sample {
        name: "বিয়ের ভিডিও.mp4",
        category: "Video",
        status: "Downloading",
        state: 1,
        progress: 0.62,
        percent: "62%",
        meta: "1.4 GB · 8.2 MB/s · 1m 5s left · Video",
        failure: "",
        stop_reason: "",
        can_resume: false,
        start_over: false,
        can_delete: false,
    },
    Sample {
        name: "Quarterly report.pdf",
        category: "Documents",
        status: "Downloading",
        state: 1,
        progress: 0.28,
        percent: "28%",
        meta: "52 MB · 2.4 MB/s · 16s left · Documents",
        failure: "",
        stop_reason: "",
        can_resume: false,
        start_over: false,
        can_delete: false,
    },
    Sample {
        name: "Album remaster.flac",
        category: "Music",
        status: "Paused",
        state: 2,
        progress: 0.38,
        percent: "38%",
        meta: "612 MB · Music",
        failure: "",
        stop_reason: "",
        can_resume: false,
        start_over: false,
        can_delete: false,
    },
    Sample {
        name: "Holiday photos.zip",
        category: "Other",
        status: "Queued",
        state: 0,
        progress: 0.0,
        percent: "0%",
        meta: "2.1 GB · Other",
        failure: "",
        stop_reason: "",
        can_resume: false,
        start_over: false,
        can_delete: false,
    },
    Sample {
        name: "Affinity x64.msix",
        category: "Programs",
        status: "Done",
        state: 3,
        progress: 1.0,
        percent: "100%",
        meta: "284 MB · Programs",
        failure: "",
        stop_reason: "",
        can_resume: false,
        start_over: false,
        can_delete: true,
    },
    Sample {
        name: "Design assets.zip",
        category: "Other",
        status: "Done",
        state: 3,
        progress: 1.0,
        percent: "100%",
        meta: "1.1 GB · Other",
        failure: "",
        stop_reason: "",
        can_resume: false,
        start_over: false,
        can_delete: true,
    },
];

const SAMPLES: [Sample; 7] = [
    Sample {
        name: "Affinity x64.msix",
        category: "Programs",
        status: "Done",
        state: 3,
        progress: 1.0,
        percent: "100%",
        meta: "284 MB · Programs",
        failure: "",
        stop_reason: "",
        can_resume: false,
        start_over: false,
        can_delete: true,
    },
    Sample {
        name: "সিনেমা-নতুন-ফাইল.mkv",
        category: "Video",
        status: "Downloading",
        state: 1,
        progress: 0.62,
        percent: "62%",
        meta: "1.4 GB · 8.2 MB/s · 1m 40s left · Video",
        failure: "",
        stop_reason: "",
        can_resume: false,
        start_over: false,
        can_delete: false,
    },
    Sample {
        name: "Holiday photos.zip",
        category: "Other",
        status: "Paused",
        state: 2,
        progress: 0.38,
        percent: "38%",
        meta: "612 MB · Other",
        failure: "",
        stop_reason: "",
        can_resume: false,
        start_over: false,
        can_delete: false,
    },
    Sample {
        name: "Album remaster.flac",
        category: "Music",
        status: "Queued",
        state: 0,
        progress: 0.0,
        percent: "0%",
        meta: "96 MB · Music",
        failure: "",
        stop_reason: "",
        can_resume: false,
        start_over: false,
        can_delete: false,
    },
    Sample {
        name: "Broken link.pdf",
        category: "Documents",
        status: "Failed",
        state: 4,
        progress: 0.21,
        percent: "21%",
        meta: "Documents · The website could not be reached.",
        failure: "The website could not be reached.",
        stop_reason: "",
        can_resume: false,
        start_over: false,
        can_delete: false,
    },
    Sample {
        name: "Archive backup.7z",
        category: "Other",
        status: "Retrying",
        state: 5,
        progress: 0.74,
        percent: "74%",
        meta: "2.1 GB · Other · Connection lost.",
        failure: "Connection lost.",
        stop_reason: "",
        can_resume: false,
        start_over: false,
        can_delete: false,
    },
    Sample {
        name: "Big backup.zip",
        category: "Other",
        status: "Stopped",
        state: 6,
        progress: 0.48,
        percent: "48%",
        meta: "Not enough space on C:",
        failure: "",
        stop_reason: "Not enough space on C:",
        can_resume: true,
        start_over: false,
        can_delete: false,
    },
];

fn row(sample: &Sample) -> DownloadRow {
    DownloadRow {
        gid: sample.name.into(),
        name: sample.name.into(),
        meta: sample.meta.into(),
        meta_short: sample.meta.into(),
        category: sample.category.into(),
        icon: CATEGORIES
            .iter()
            .find(|(name, _, _)| *name == sample.category)
            .map(|(_, icon, _)| *icon)
            .unwrap_or("file")
            .into(),
        progress: sample.progress,
        percent: sample.percent.into(),
        status: sample.status.into(),
        state: sample.state,
        failure: sample.failure.into(),
        stop_reason: sample.stop_reason.into(),
        can_resume: sample.can_resume,
        start_over: sample.start_over,
        can_delete: sample.can_delete,
    }
}

/// Build the rows, category counts and summary line for one preview mode.
pub fn data(spec: &str) -> (Vec<DownloadRow>, Vec<CategoryRow>, String, i32) {
    let mut rows: Vec<DownloadRow> = Vec::new();
    if spec == "hero" {
        rows = HERO.iter().map(row).collect();
    } else if spec == "tray" {
        // The popup's status card holds four rows at its fixed 460x600 size.
        // Showing the four unfinished items keeps every row whole and matches
        // the note "Downloads keep running".
        rows = HERO
            .iter()
            .filter(|sample| sample.state != 3)
            .map(row)
            .collect();
    } else if spec == "states" {
        rows = SAMPLES.iter().map(row).collect();
    } else if spec == "paused" {
        rows = vec![row(&SAMPLES[2])];
    } else if spec == "bars" {
        // Exact stops used by the progress-bar acceptance check. The 100% row
        // stays "Downloading" so the full fill is visible; Done hides the bar.
        let bars = [
            (0.0_f32, "0%", "Queued"),
            (0.01, "1%", "Downloading"),
            (0.21, "21%", "Downloading"),
            (0.43, "43%", "Paused"),
            (0.62, "62%", "Downloading"),
            (0.74, "74%", "Retrying"),
            (0.99, "99%", "Downloading"),
            (1.0, "100%", "Downloading"),
        ];
        for (index, (progress, percent, status)) in bars.iter().enumerate() {
            rows.push(DownloadRow {
                gid: format!("bar-{index}").into(),
                name: format!("Progress {percent}.zip").into(),
                meta: "Sample file · Other".into(),
                meta_short: "Sample file · Other".into(),
                category: "Other".into(),
                icon: "file".into(),
                progress: *progress,
                percent: (*percent).into(),
                status: (*status).into(),
                state: if *status == "Retrying" { 5 } else { 1 },
                failure: if *status == "Retrying" {
                    "Connection lost."
                } else {
                    ""
                }
                .into(),
                stop_reason: "".into(),
                can_resume: false,
                start_over: false,
                can_delete: false,
            });
        }
    } else if let Some(count) = spec.strip_prefix("rows:") {
        let count = count.parse::<usize>().unwrap_or(8);
        for index in 0..count {
            let sample = &SAMPLES[index % SAMPLES.len()];
            let mut row = row(sample);
            row.gid = format!("preview-{index}").into();
            row.name = if index < SAMPLES.len() {
                sample.name.into()
            } else {
                format!("File {:03}.zip", index + 1).into()
            };
            row.progress = if sample.state == 3 {
                1.0
            } else {
                ((index * 7) % 100) as f32 / 100.0
            };
            row.percent = format!("{}%", (row.progress * 100.0).round() as i32).into();
            rows.push(row);
        }
    }

    let categories: Vec<CategoryRow> = CATEGORIES
        .iter()
        .map(|(name, _, folder)| CategoryRow {
            name: SharedString::from(*name),
            folder: SharedString::from(*folder),
            count: rows
                .iter()
                .filter(|row| row.category.as_str() == *name)
                .count() as i32,
        })
        .collect();

    let done = rows.iter().filter(|row| row.state == 3).count();
    let active = rows.iter().filter(|row| row.state == 1).count();
    let retrying = rows.iter().filter(|row| row.state == 5).count();
    let stopped = rows.iter().filter(|row| row.state == 6).count();
    let mut summary = format!(
        "{} {} · {done} completed",
        rows.len(),
        if rows.len() == 1 {
            "download"
        } else {
            "downloads"
        }
    );
    if active > 0 {
        summary.push_str(&format!(" · {active} downloading"));
    }
    if retrying > 0 {
        summary.push_str(&format!(" · {retrying} retrying"));
    }
    if stopped > 0 {
        summary.push_str(&format!(" · {stopped} stopped"));
    }
    let total = rows.len() as i32;
    (rows, categories, summary, total)
}

/// Put preview data into the window.
pub fn apply(ui: &crate::AppWindow, spec: &str) {
    let (rows, categories, summary, total) = data(spec);
    ui.set_downloads(ModelRc::new(VecModel::from(rows)));
    ui.set_categories(ModelRc::new(VecModel::from(categories)));
    ui.set_summary(summary.into());
    ui.set_total_downloads(total);
}

/// Put sample rows into the compact popup and open its status mode. The rows
/// are reversed because the popup shows the newest download first.
pub fn apply_quick(quick: &crate::QuickWindow, spec: &str) {
    let (mut rows, _, summary, _) = data(spec);
    rows.reverse();
    let (running, queued, paused, failed) = crate::app::quick_counts(&rows);
    quick.set_mode(1);
    quick.set_downloads(ModelRc::new(VecModel::from(rows)));
    quick.set_summary(summary.into());
    quick.set_running_count(running);
    quick.set_queued_count(queued);
    quick.set_paused_count(paused);
    quick.set_failed_count(failed);
}
