mod adapter;
mod aggregate;
mod capture;
mod capture_control;
mod process;
mod ui;

use std::io;
use std::sync::mpsc::TryRecvError;
use std::thread;
use std::time::{Duration, Instant};

fn main() -> io::Result<()> {
    capture_control::install_ctrl_handler().map_err(io::Error::other)?;
    let events = match capture::Capture::start() {
        Ok(events) => events,
        Err(error) => {
            eprintln!("Capture unavailable: {}", error.0);
            return Ok(());
        }
    };
    println!("NetScope — Windows network usage monitor");
    println!("Capture starting. Press Ctrl+C to exit. Elevated terminal may be required.");
    let start = Instant::now();
    let mut aggregate = aggregate::Aggregate::default();
    let mut adapter_tracker = adapter::AdapterTracker::default();
    let mut capture_state = String::from("running");
    loop {
        let now = start.elapsed();
        loop {
            match events.try_recv() {
                Ok(capture::CaptureMessage::Event(event)) => aggregate.record_at(event, now),
                Ok(capture::CaptureMessage::Loss(loss)) => {
                    if loss.query_failed {
                        capture_state = format!(
                            "degraded (ETW loss query failed; last known events: {}, buffers: {})",
                            loss.events_lost, loss.buffers_lost
                        );
                    } else {
                        capture_state = format!(
                            "degraded (ETW lost events: {}, buffers: {})",
                            loss.events_lost, loss.buffers_lost
                        );
                    }
                }
                Ok(capture::CaptureMessage::Stopped(loss)) => {
                    if loss.query_failed {
                        capture_state = format!(
                            "stopped (ETW loss query failed; last known events: {}, buffers: {})",
                            loss.events_lost, loss.buffers_lost
                        );
                    } else {
                        capture_state = format!(
                            "stopped (ETW lost events: {}, buffers: {})",
                            loss.events_lost, loss.buffers_lost
                        );
                    }
                    break;
                }
                Ok(capture::CaptureMessage::Error(error)) => {
                    eprintln!("Capture stopped: {error}");
                    return Ok(());
                }
                Err(TryRecvError::Disconnected) => {
                    eprintln!("Capture channel closed.");
                    return Ok(());
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        let current_counters = adapter::adapter_counters().map_err(io::Error::other)?;
        let adapter = adapter_tracker.sample(&current_counters);
        aggregate.refresh_process_names(&process::process_names());
        let usage = aggregate.snapshot_at(now);
        ui::render(&usage, adapter, &capture_state)?;
        if capture_state.starts_with("stopped") {
            break;
        }
        thread::sleep(Duration::from_secs(1));
    }
    Ok(())
}
