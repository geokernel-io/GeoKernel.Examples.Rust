# AgentMapAssistant — Rust

Ask for map operations in plain language ("Show the buildings within 150 m of a school in
red") and watch them run as a validated, previewed and recorded GeoKernel workflow. The
planner (an LLM, or the offline demo) only proposes a **workflow DSL v2** plan (ADR-0007);
GeoKernel validates it, the plan is shown before anything runs, steps that change data need
your confirmation of that exact plan, and every executed workflow can be undone and is
recorded with hash-chained provenance. Rust port of the Qt `AgentMapAssistant` example.

The SDK agent panel (roadmap AGT-05) is docked next to the map with
`window.add_agent_panel(&runtime, {groundingNotes, preparedPlans})`: the Try list, the
conversation, the plan preview with Run / Confirm and run and Discard, Undo last and
Provenance.... The panel plans on a worker thread, so the window keeps responding; the
example's own code only loads the layers and pumps events.

## Requirements and run

Requires Windows x64, Rust/Cargo with the MSVC toolchain and a valid GeoKernel license. The
agent API ships after geokernel **1.5.40**; until that release, run against the
GeoKernel.Rust sources and a native runtime built from source. This example has its own
Cargo workspace; `run.ps1` patches in the sources for the run:

```powershell
$env:GEOKERNEL_RUST_SOURCE = "D:\projects\GeoKernel.Rust"
$env:GEOKERNEL_BIN = "D:\projects\GeoKernel\outputs\build\Release"
.\run.ps1 -Release
```

`.\run.ps1 -Smoke` drives the panel through the six prepared requests with
`window.agent_panel_command` (confirming the two that change data), undoes the last one,
prints one line per request and exits with 0 when everything ran. It always uses the
prepared plans (`"llm": false`).

Without the patch, geokernel 1.5.40 from crates.io does not compile this example
(`ViewerWindow::agent` is missing). The `Cargo.lock` is not committed while the dependency
is patched; it will be pinned like the other standalone examples after the release.

## Planner: offline demo or an LLM

Without configuration the example runs in **offline demo mode**: the six requests under
**Try** have prepared plans in [data/agent-demo.json](data/agent-demo.json), exactly as a
model would return them, and they go through the same validation, preview, confirmation,
execution, undo and provenance. Other requests are answered with how to enable a model. No
network access is needed.

To plan your own requests (typed under **Your request**, then **Send**), set the provider
before starting:

| Provider | Environment |
|---|---|
| Anthropic | `GEOKERNEL_LLM_PROVIDER=anthropic`, `ANTHROPIC_API_KEY` (model defaults to `claude-opus-5-5`) |
| OpenAI | `GEOKERNEL_LLM_PROVIDER=openai`, `GEOKERNEL_LLM_MODEL`, `OPENAI_API_KEY` |
| Ollama (local) | `GEOKERNEL_LLM_PROVIDER=ollama`, `GEOKERNEL_LLM_MODEL`, optional `GEOKERNEL_LLM_BASE_URL` |

Keys are read by the native code when a request is made and never appear in the log, errors
or provenance. The model receives the request, the layer list with field names and the field
notes from `agent-demo.json` — no feature data.

## Workflow

1. The map shows a synthetic neighbourhood: 352 buildings (`ref`, `use`, `floors`,
   `year_built`, `status`), 4 schools, 3 parks and 16 streets.
2. Pick a request under **Try** and click **Ask**, or type one and click **Send**.
3. The **Plan** box lists every step of the plan with its category, effects and
   parameters before anything runs. A plan that fails validation is rejected with the reason.
4. **Run** executes read-only and view-only plans. Plans that change or delete data show
   **Confirm and run**, which passes that plan's `planId` as the confirmation.
5. Results follow in the log: tables row by row, measurements with units, feature counts.
6. **Undo last** reverts every step of the most recent workflow.
7. **Provenance...** shows the hash-chained execution records.

Edits only apply to result layers in memory; the GeoJSON files are never modified. The data
is a synthetic, deterministic neighbourhood shared with the Qt, .NET, Python and Electron
versions (street names borrowed from Kadıköy, Istanbul; geometry and attributes invented).
Step output hashes are content-based, so the same request gives the same hashes in every
language.
