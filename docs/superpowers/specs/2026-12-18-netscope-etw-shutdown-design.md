# ETW shutdown and loss status design

## Intent
Make NetScope stop its ETW session cleanly on Ctrl+C and surface ETW event/buffer loss while monitoring, instead of reporting only after `ProcessTrace` returns.

## Goals
- Preserve a single owner for ETW session lifecycle: collector thread starts, queries, and stops its session.
- Let Ctrl+C request shutdown without calling ETW APIs from the console handler.
- Publish capture startup/running/degraded/stopped state and cumulative ETW loss counters to the dashboard.
- Ensure cleanup runs on normal stop and collector errors after `StartTraceW` succeeds.

## Non-goals
- No forced termination of collector thread, process persistence, ETW service installation, or unrelated capture/parser redesign.
- No claim that live ETW loss query is validated until exercised on Windows with real ETW.

## Approaches considered
1. Event-based stop request plus collector-owned query/stop (selected): console handler sets a stop signal; collector periodically checks it while consuming events, queries its own logger, reports status changes/loss, and stops the logger before returning. This keeps ETW ownership in one thread and keeps the handler minimal.
2. Call `ControlTraceW(STOP)` from the console handler: fewer messages, but moves ETW API work and lifecycle races into the control-handler context.

## Proposed interfaces and behavior
- Replace event-only receiver items with a typed capture message carrying network events, status snapshots, or terminal errors.
- Add `Capture::request_stop()` or a shared stop signal used by the console handler; collector polls with a bounded interval while `ProcessTrace` consumes events.
- Register `SetConsoleCtrlHandler` in `main`; on Ctrl+C, request stop and return handled. Main continues draining capture messages until a stopped status/terminal result, then joins collector.
- Query ETW loss using `ControlTraceW(..., EVENT_TRACE_CONTROL_QUERY)` into a correctly initialized properties buffer owned by the collector. Report cumulative `EventsLost`/`RealTimeBuffersLost` when changed. Treat query errors as degraded status, not as zero loss.
- Ensure collector calls `ControlTraceW(..., EVENT_TRACE_CONTROL_STOP)` on its own session on every post-start exit path, and uses the queried counters rather than the original `StartTraceW` properties as final loss values.
- Render capture state and loss counts in UI; no data is fabricated during startup/failure.

## Verification
- Unit tests for stop signaling, typed status/loss rendering, and loss-counter change handling.
- `cargo fmt --check`, `cargo test --locked`, `cargo check --locked --target x86_64-pc-windows-msvc`, and release build.
- Live Windows check remains outstanding: start monitoring, generate network activity, press Ctrl+C, verify exit and that a second run can start; verify dashboard reports queried loss values when ETW reports nonzero counts.

## Open implementation choice
If `ProcessTrace` cannot be safely interrupted by the collector's own `ControlTraceW(STOP)` while it is blocked, use the documented real-time consumer close mechanism with a small lifecycle wrapper; do not introduce a second thread that also owns/stops the session.
