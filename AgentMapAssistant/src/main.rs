//! Agent Map Assistant: natural-language map requests as validated, previewed and recorded
//! workflows. A planner (an LLM, or the offline demo with prepared plans) proposes a workflow
//! DSL v2 plan; GeoKernel validates it, the plan is shown before anything runs, steps that
//! change data need the user's confirmation of that exact plan, and every executed workflow is
//! undoable and recorded with hash-chained provenance. Rust port of the Qt example, built on the
//! SDK agent panel (`window.add_agent_panel`, roadmap AGT-05): the panel plans on a worker
//! thread, previews, runs, undoes and shows provenance.
//!
//! `cargo run [-- --smoke]`: --smoke drives the panel through the six prepared requests with
//! `window.agent_panel_command`, prints one line per request and exits.
//!
//! Needs geokernel with the agent panel (newer than 1.5.40).
use geokernel::{Runtime, ViewerWindow};
use serde_json::{json, Value};
use std::{
    error::Error,
    path::{Path, PathBuf},
    time::Duration,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const TITLE: &str = "Agent Map Assistant";

// Bottom to top; each new layer becomes index 0.
const LAYERS: [(&str, &str); 4] = [
    ("parks.geojson", r##"{"fillColor":"#A1D99B","fillOpacity":255,"lineColor":"#41AB5D","lineWidth":1.0}"##),
    ("streets.geojson", r##"{"lineColor":"#9E9E9E","lineWidth":3.0}"##),
    ("buildings.geojson", r##"{"fillColor":"#E7D8C3","fillOpacity":255,"lineColor":"#A08B70","lineWidth":0.8}"##),
    ("schools.geojson", r##"{"pointColor":"#2171B5","fillColor":"#2171B5","lineColor":"#08306B","pointSize":12.0,"lineWidth":1.2}"##),
];

/// The last non-empty result line printed for `request` in the panel's conversation.
fn last_report_line(conversation: &str, request: &str) -> String {
    let lines: Vec<&str> = conversation.lines().collect();
    let start = lines.iter().rposition(|line| *line == format!("You: {request}")).map_or(0, |i| i + 1);
    lines[start..]
        .iter()
        .take_while(|line| !line.starts_with("Map: "))
        .map(|line| line.trim_start_matches("Result: ").trim())
        .filter(|line| !line.is_empty())
        .last()
        .unwrap_or_default()
        .to_owned()
}

fn smoke(runtime: &Runtime, window: &mut ViewerWindow, demo: &Value) -> Result<bool> {
    let wait_idle = |window: &mut ViewerWindow| -> Result<Value> {
        let mut state = window.agent_panel_command(runtime, r#"{"action":"state"}"#)?;
        for _ in 0..1000 {
            if state["busy"] != true {
                break;
            }
            window.process_events();
            std::thread::sleep(Duration::from_millis(5));
            state = window.agent_panel_command(runtime, r#"{"action":"state"}"#)?;
        }
        Ok(state)
    };
    let requests = demo["requests"].as_array().ok_or("agent-demo.json has no requests")?;
    for item in requests {
        let request = item["request"].as_str().unwrap_or_default();
        window.agent_panel_command(runtime, &json!({"action":"submit","request":request}).to_string())?;
        let state = wait_idle(window)?;
        let last = |state: &Value| state["conversation"].as_str().unwrap_or_default().lines().last().unwrap_or_default().to_owned();
        if state["hasPlan"] != true {
            return Err(format!("No plan for '{request}': {}", last(&state)).into());
        }
        let confirmed = state["needsConfirmation"] == true;
        let ran = window.agent_panel_command(runtime, r#"{"action":"run"}"#)?;
        if ran["ran"] != true || !last(&ran).starts_with("Map: Done:") {
            return Err(format!("'{request}' did not run: {}", last(&ran)).into());
        }
        let report = last_report_line(ran["conversation"].as_str().unwrap_or_default(), request);
        println!("{request}{}: {report}", if confirmed { " [confirmed]" } else { "" });
    }
    let before = window.agent_panel_command(runtime, r#"{"action":"state"}"#)?["undoableWorkflows"].as_i64().unwrap_or(0);
    let undone = window.agent_panel_command(runtime, r#"{"action":"undo"}"#)?;
    let records = window.agent_panel_command(runtime, r#"{"action":"provenance"}"#)?["provenance"]["records"]
        .as_array()
        .map_or(0, Vec::len);
    let ok = undone["undone"] == true && undone["undoableWorkflows"].as_i64() == Some(before - 1) && records == requests.len();
    println!("undo: {}; provenance: {records} executed workflow(s)", if ok { "ok" } else { "failed" });
    println!("smoke: {}", if ok { "passed" } else { "failed" });
    Ok(ok)
}

fn run(runtime: &Runtime, window: &mut ViewerWindow, data: &Path, smoke_test: bool) -> Result<bool> {
    let demo: Value = serde_json::from_str(&std::fs::read_to_string(data.join("agent-demo.json"))?)?;
    window.add_navigation_toolbar();
    window.show()?;
    window.process_events();
    {
        let mut viewer = window.viewer();
        for (file, style) in LAYERS {
            let path = data.join(file);
            if !viewer.add_layer_file(path.to_str().ok_or("Invalid data path")?)? {
                return Err(format!("{file} could not be loaded").into());
            }
            viewer.set_layer_style_json(0, style)?;
        }
        viewer.refresh_layers()?;
        viewer.full_extent()?;
    }
    // The panel plans with the LLM when GEOKERNEL_LLM_PROVIDER is set, otherwise with the prepared
    // plans; the smoke test always uses the prepared plans ("llm": false).
    let mut configuration = json!({
        "title": "Map assistant",
        "width": 440,
        "groundingNotes": demo["groundingNotes"],
        "preparedPlans": demo["requests"],
    });
    if smoke_test {
        configuration["llm"] = json!(false);
    }
    window.add_agent_panel(runtime, &configuration.to_string())?;
    if smoke_test {
        return smoke(runtime, window, &demo);
    }
    while window.is_visible()? {
        window.process_events();
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(true)
}

fn main() -> Result<()> {
    let data = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data");
    let smoke_test = std::env::args().skip(1).any(|argument| argument == "--smoke");
    // This process owns the main thread and loads the trusted runtime named by GEOKERNEL_BIN.
    let runtime = unsafe { Runtime::from_env()? };
    let outcome = (|| {
        let mut window = unsafe { ViewerWindow::new(&runtime, TITLE, 1360, 820)? };
        run(&runtime, &mut window, &data, smoke_test)
    })();
    let shutdown = unsafe { runtime.shutdown_viewer_application() };
    let passed = match outcome {
        Ok(passed) => passed,
        Err(error) if smoke_test => {
            eprintln!("smoke: failed: {error}");
            false
        }
        Err(error) => return Err(error),
    };
    shutdown?;
    if !passed {
        std::process::exit(2);
    }
    Ok(())
}
