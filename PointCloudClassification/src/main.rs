//! PointCloudClassification: classify every point of an aerial LiDAR crop with a GeoKernel AI model
//! (`Ai::classify_point_cloud`, C ABI `GeoKernelAI_ClassifyPointCloud`) and compare the result with
//! the provider's own classes in the Viewer3D point preview. Rust port of the Qt example.
//!
//! The sample and model archives are downloaded once (`curl.exe`), SHA-256 verified (archive and
//! every file), extracted (`tar.exe`) and cached in `../data`. `--sample-archive <zip>` /
//! `--model-archive <zip>` use local copies; `--smoke` classifies on the CPU, prints the result and
//! exits.

mod point_cloud;

use geokernel::{Runtime, ViewerWindow};
use point_cloud::PointCloud;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc::{channel, Receiver},
    thread,
    time::Duration,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Outcome<T> = std::result::Result<T, String>;

const TITLE: &str = "PointCloudClassification — GeoKernel";
const SAMPLE_ASSETS: &str = include_str!("../sample-assets.json");
const MODEL_ASSETS: &str = include_str!("../model-assets.json");
const PREVIEW_POINTS: i32 = 250000;
const PROVIDER: i32 = 1;
const CLASSIFY: i32 = 2;
const PROGRESS: i32 = 3;
const DISPLAY: i32 = 4;
const RESET: i32 = 5;
const DISPLAYS: [&str; 4] = ["AI classes", "Source classes (swisstopo)", "Height", "Intensity"];
// Point styles of GeoKernel3D_SetPointCloudStyle.
const HEIGHT: i32 = 1;
const INTENSITY: i32 = 2;
const CLASSIFICATION: i32 = 3;
const NOTE: &str = "The model labels every point; the preview shows 250,000 evenly sampled points, the same ones for \
    the AI and the source classes. IoU compares with the provider's classes mapped to the model's classes (3/4/5 \
    vegetation, 1 other).<br>Left drag: pan | Wheel/right drag: zoom | Middle/Ctrl+left drag: orbit | Shift+left drag: look";

fn option(name: &str) -> Option<PathBuf> {
    let arguments: Vec<String> = std::env::args().collect();
    let index = arguments.iter().position(|argument| argument == name)?;
    arguments.get(index + 1).map(|value| std::path::absolute(value).unwrap_or_else(|_| PathBuf::from(value)))
}

fn hash(path: &Path) -> Result<String> {
    let Ok(mut file) = fs::File::open(path) else { return Ok(String::new()) };
    let mut digest = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    Ok(digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

fn verified(assets: &Value, folder: &Path) -> Result<bool> {
    let files = assets["files"].as_object().ok_or("The asset description has no files")?;
    for (name, sha) in files {
        if hash(&folder.join(name))? != sha.as_str().unwrap_or_default() {
            return Ok(false);
        }
    }
    Ok(!files.is_empty())
}

/// `{"url", "archive", "cache", "bytes", "sha256", "files": {"relative/path": "sha256"}}` -> verified `data/<cache>`.
fn prepare_assets(assets: &Value, local: Option<PathBuf>, data: &Path) -> Result<PathBuf> {
    let text = |key: &str| assets[key].as_str().map(str::to_owned).ok_or(format!("The asset description has no {key}"));
    let folder = data.join(text("cache")?);
    if verified(assets, &folder)? {
        return Ok(folder);
    }
    fs::create_dir_all(data)?;
    let archive = local.clone().unwrap_or_else(|| data.join(text("archive").unwrap_or_default()));
    let expected = text("sha256")?;
    if local.is_none() && hash(&archive)? != expected {
        let partial = archive.with_extension("part");
        let status = Command::new("curl.exe")
            .args(["--fail", "--location", "--silent", "--show-error", "--output"])
            .arg(&partial)
            .arg(text("url")?)
            .status()?;
        if !status.success() {
            let _ = fs::remove_file(&partial);
            return Err(format!("Download of {} failed.", text("url")?).into());
        }
        fs::rename(&partial, &archive)?;
    }
    if hash(&archive)? != expected {
        return Err(format!("{} does not match its published checksum.", archive.display()).into());
    }
    let staging = data.join(format!("extract-{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging)?;
    let extracted = Command::new("tar.exe").arg("-xf").arg(&archive).arg("-C").arg(&staging).status()?.success();
    if !extracted || !verified(assets, &staging)? {
        let _ = fs::remove_dir_all(&staging);
        return Err(format!("The files of {} do not match their checksums.", archive.display()).into());
    }
    let _ = fs::remove_dir_all(&folder);
    fs::rename(&staging, &folder)?;
    if local.is_none() {
        let _ = fs::remove_file(&archive);
    }
    Ok(folder)
}

/// The viewer's classification colours (ASPRS / LiDAR HD codes).
fn class_color(code: i64) -> &'static str {
    const BASE: [&str; 10] = ["#aaaaaa", "#e6d2a0", "#966941", "#46b950", "#1e9132", "#0f691e", "#eb5f41", "#eb28eb", "#e6c81e", "#328cf0"];
    match code {
        10 => "#7d55a5",
        11 => "#5f5f64",
        12 => "#cdcdcd",
        13..=16 => "#faa528",
        17 => "#a53ccd",
        18 => "#ff008c",
        64 => "#00bec8",
        65 => "#ff96c8",
        66 => "#b996ff",
        _ => BASE[code.rem_euclid(10) as usize],
    }
}

fn number(value: i64) -> String {
    let digits = value.abs().to_string();
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    if value < 0 { format!("-{grouped}") } else { grouped }
}

/// The class table and summary as HTML for the log panel (and plain lines for --smoke).
fn report(result: &Value) -> (String, Vec<String>) {
    let total = result["points"].as_i64().unwrap_or(0);
    let evaluation = &result["evaluation"];
    let score = |name: &str| evaluation["classes"].as_array().and_then(|classes| classes.iter().find(|c| c["name"] == name));
    let mut html = String::from("<table cellspacing='0' cellpadding='3'><tr><th align='left'>Class</th><th align='right'>AI points</th>\
        <th align='right'>Share</th><th align='right'>Source points</th><th align='right'>IoU</th></tr>");
    let mut lines = Vec::new();
    for class in result["classes"].as_array().into_iter().flatten() {
        let name = class["name"].as_str().unwrap_or("");
        let code = class["code"].as_i64().unwrap_or(0);
        let points = class["points"].as_i64().unwrap_or(0);
        let reference = score(name).and_then(|s| s["referencePoints"].as_i64());
        let iou = match (score(name), reference) {
            (Some(s), Some(r)) if r > 0 => format!("{:.3}", s["iou"].as_f64().unwrap_or(0.0)),
            _ => "–".into(),
        };
        let share = if total > 0 { format!("{:.1} %", 100.0 * points as f64 / total as f64) } else { "–".into() };
        let reference = reference.map(number).unwrap_or_else(|| "–".into());
        html += &format!("<tr><td><span style='color:{}'>■</span> {name} ({code})</td><td align='right'>{}</td><td align='right'>{share}</td>\
            <td align='right'>{reference}</td><td align='right'>{iou}</td></tr>", class_color(code), number(points));
        lines.push(format!("{name} ({code}) {points} iou {iou}"));
    }
    html += "</table>";
    let mut summary = format!("{} points in {} windows on {}, {:.1} s.", number(total), result["windows"],
        result["provider"].as_str().unwrap_or(""), result["elapsedMilliseconds"].as_f64().unwrap_or(0.0) / 1000.0);
    if let Some(reason) = result["fallbackReason"].as_str().filter(|reason| !reason.is_empty()) {
        summary += &format!(" {reason}");
    }
    if evaluation.is_object() {
        summary += &format!("<br>Agreement with the source classes: {:.1} % of points; mean IoU {:.3} over the {} classes the source contains.",
            100.0 * evaluation["overallAccuracy"].as_f64().unwrap_or(0.0), evaluation["meanIou"].as_f64().unwrap_or(0.0),
            evaluation["meanIouClasses"]);
    }
    lines.push(summary.replace("<br>", " "));
    (format!("{html}<br>{summary}<br><br>{NOTE}"), lines)
}

struct App {
    cloud: PointCloud,
    input: Option<PathBuf>,
    output: PathBuf,
    package: PathBuf,
    loaded: Option<PathBuf>,
    loading: bool,
    busy: bool,
    classified: bool,
    framed: bool,
    display: usize,
    provider: &'static str,
    preparing: Option<Receiver<Outcome<(PathBuf, PathBuf)>>>,
    classifying: Option<Receiver<Outcome<Value>>>,
}

impl App {
    fn controls(&self, window: &mut ViewerWindow) -> Result<()> {
        let ready = self.input.is_some();
        window.set_control_enabled(CLASSIFY, !self.busy && ready)?;
        window.set_control_enabled(PROVIDER, !self.busy)?;
        window.set_control_enabled(DISPLAY, !self.busy && ready)?;
        Ok(())
    }

    fn show(&mut self, window: &mut ViewerWindow) -> Result<()> {
        let Some(input) = self.input.clone() else { return Ok(()) };
        let file = if self.display == 0 && self.classified { self.output.clone() } else { input };
        let style = match self.display { 0 | 1 => CLASSIFICATION, 2 => HEIGHT, _ => INTENSITY };
        self.cloud.style(style)?;
        if self.loaded.as_ref() != Some(&file) {
            self.cloud.load(&file, PREVIEW_POINTS)?;
            self.loaded = Some(file);
            self.loading = true;
            self.busy = true;
            window.set_status_text("Reading the point cloud preview…")?;
        }
        Ok(())
    }

    fn classify(&mut self, window: &mut ViewerWindow, provider: &str) -> Result<()> {
        let Some(input) = self.input.clone() else { return Ok(()) };
        let request = json!({"packagePath": self.package, "inputPath": input, "outputPath": self.output,
            "provider": provider, "fallbackToCpu": true}).to_string();
        let (sender, receiver) = channel();
        thread::spawn(move || {
            // A worker runtime keeps the window responsive while every point is classified.
            let outcome = (|| -> Result<Value> {
                let runtime = unsafe { Runtime::from_env()? };
                let mut ai = runtime.ai()?;
                Ok(serde_json::from_str(&ai.classify_point_cloud(&request)?)?)
            })();
            let _ = sender.send(outcome.map_err(|error| error.to_string()));
        });
        self.classifying = Some(receiver);
        self.busy = true;
        window.set_control_value(PROGRESS, 0.0, "")?;
        window.set_status_text("Classifying every point…")?;
        Ok(())
    }
}

fn run(window: &mut ViewerWindow, smoke: bool) -> Result<()> {
    let events = window.add_control_panel(&json!({"title":"Zurich, swissSURFACE3D — 300 × 300 m aerial LiDAR crop","width":420,"controls":[
        {"id":PROVIDER,"type":"combo","label":"Run on","options":["CPU","CUDA (falls back to CPU)"],"value":"CPU"},
        {"id":CLASSIFY,"type":"button","text":"Classify with AI"},
        {"id":PROGRESS,"type":"progress","label":"Progress","value":0},
        {"id":DISPLAY,"type":"combo","label":"Display","options":DISPLAYS,"value":DISPLAYS[1]},
        {"id":RESET,"type":"button","text":"Reset view"}
    ]}).to_string())?;
    window.add_log_panel("Classes")?;
    window.append_log(&format!("Not classified yet.<br><br>{NOTE}"))?;
    window.set_attribution_text("Point cloud: swisstopo swissSURFACE3D (free geodata, attribution required) · Model: GeoKernel, trained on IGN FRACTAL (Etalab Open Licence 2.0)")?;
    window.show()?;
    window.process_events();
    let bin = PathBuf::from(std::env::var_os("GEOKERNEL_BIN").ok_or("Set GEOKERNEL_BIN to the native GeoKernel runtime")?);
    let parent = window.viewer().get_native_handle()?;
    // The adapter is destroyed before its parent window and the Qt runtime.
    let cloud = unsafe { PointCloud::new(parent, &bin.join("GeoKernel.Viewer3D.dll"))? };
    let data = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../data");
    let (sender, receiver) = channel();
    thread::spawn(move || {
        let outcome = (|| -> Result<(PathBuf, PathBuf)> {
            let sample = prepare_assets(&serde_json::from_str(SAMPLE_ASSETS)?, option("--sample-archive"), &data)?;
            let model = prepare_assets(&serde_json::from_str(MODEL_ASSETS)?, option("--model-archive"), &data)?;
            Ok((sample, model))
        })();
        let _ = sender.send(outcome.map_err(|error| error.to_string()));
    });
    let mut app = App { cloud, input: None, output: PathBuf::new(), package: PathBuf::new(), loaded: None, loading: false,
        busy: true, classified: false, framed: false, display: 1, provider: "cpu", preparing: Some(receiver), classifying: None };
    window.set_status_text("Preparing the point cloud and the model…")?;
    while window.is_visible()? {
        window.process_events();
        if !window.is_visible()? {
            break;
        }
        app.cloud.resize()?;
        while let Ok(event) = events.try_recv() {
            let result: Result<()> = match event.id {
                PROVIDER => {
                    app.provider = if event.text.starts_with("CUDA") { "cuda" } else { "cpu" };
                    Ok(())
                }
                CLASSIFY if !app.busy => {
                    let provider = app.provider;
                    app.classify(window, provider)
                }
                DISPLAY if !app.busy => match DISPLAYS.iter().position(|name| *name == event.text) {
                    Some(index) => {
                        app.display = index;
                        app.show(window)
                    }
                    None => Ok(()),
                },
                RESET => app.cloud.reset(),
                _ => Ok(()),
            };
            if let Err(error) = result {
                window.set_status_text(&error.to_string())?;
            }
        }
        if let Some(receiver) = &app.preparing {
            if let Ok(outcome) = receiver.try_recv() {
                app.preparing = None;
                match outcome {
                    Ok((sample, model)) => {
                        app.output = sample.join("classified").join("zurich_2677_1251_crop_ai.las");
                        fs::create_dir_all(sample.join("classified"))?;
                        app.input = Some(sample.join("zurich_2677_1251_crop.laz"));
                        app.package = model;
                        app.busy = false;
                        app.show(window)?;
                    }
                    Err(error) => {
                        app.busy = false;
                        window.set_status_text("Sample or model unavailable. Restart to retry.")?;
                        window.append_log(&format!("<br><b>{error}</b>"))?;
                        if smoke {
                            return Err(error.into());
                        }
                    }
                }
            }
        }
        if let Some(receiver) = &app.classifying {
            if let Ok(outcome) = receiver.try_recv() {
                app.classifying = None;
                app.busy = false;
                match outcome {
                    Ok(result) => {
                        let (html, lines) = report(&result);
                        window.clear_log()?;
                        window.append_log(&html)?;
                        window.set_control_value(PROGRESS, 100.0, "")?;
                        if smoke {
                            for line in lines {
                                println!("smoke | {line}");
                            }
                        }
                        app.classified = true;
                        app.loaded = None;
                        app.display = 0;
                        window.set_control_value(DISPLAY, 0.0, DISPLAYS[0])?;
                        app.show(window)?;
                    }
                    Err(error) => {
                        window.set_control_value(PROGRESS, 0.0, "")?;
                        window.set_status_text("Classification failed.")?;
                        window.append_log(&format!("<br><b>{error}</b>"))?;
                        if smoke {
                            return Err(error.into());
                        }
                    }
                }
            }
        }
        if app.loading {
            match app.cloud.poll() {
                Ok(0) => {}
                Ok(1) => {
                    app.loading = false;
                    app.busy = app.classifying.is_some();
                    if !app.framed {
                        app.framed = true;
                        app.cloud.reset()?;
                    }
                    let state = app.cloud.state()?;
                    let which = if app.loaded.as_ref() == Some(&app.output) { "AI classes" } else { "Source" };
                    window.set_status_text(&format!("{which}: {} points, preview {}.",
                        number(state["total"].as_str().unwrap_or("0").parse()?), number(state["sample"].as_str().unwrap_or("0").parse()?)))?;
                    if smoke && !app.classified {
                        app.classify(window, "cpu")?;
                    } else if smoke {
                        println!("smoke | AI preview {} points", state["sample"].as_str().unwrap_or("0"));
                        break;
                    }
                }
                Ok(_) => {
                    app.loading = false;
                    app.busy = false;
                    app.loaded = None;
                    window.set_status_text("Load ended without a point cloud.")?;
                }
                Err(error) => {
                    app.loading = false;
                    app.busy = false;
                    app.loaded = None;
                    window.set_status_text(&error.to_string())?;
                }
            }
        }
        app.controls(window)?;
        thread::sleep(Duration::from_millis(16));
    }
    Ok(())
}

fn main() -> Result<()> {
    let smoke = std::env::args().any(|argument| argument == "--smoke");
    // This process owns the main thread and loads the trusted runtime named by GEOKERNEL_BIN.
    let runtime = unsafe { Runtime::from_env()? };
    let outcome = (|| {
        let mut window = unsafe { ViewerWindow::new(&runtime, TITLE, 1360, 860)? };
        run(&mut window, smoke)
    })();
    let shutdown = unsafe { runtime.shutdown_viewer_application() };
    outcome?;
    shutdown?;
    Ok(())
}
