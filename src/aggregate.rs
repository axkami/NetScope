use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

use crate::capture::{CaptureEvent, Direction};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProcessUsage {
    pub pid: u32,
    pub name: String,
    pub sent_bytes: u64,
    pub received_bytes: u64,
    pub sent_per_sec: u64,
    pub received_per_sec: u64,
}

#[derive(Default)]
pub struct Aggregate {
    processes: BTreeMap<u32, ProcessState>,
}

#[derive(Default)]
struct ProcessState {
    name: Option<String>,
    sent_bytes: u64,
    received_bytes: u64,
    sent_samples: VecDeque<(Duration, u64)>,
    received_samples: VecDeque<(Duration, u64)>,
}

impl Aggregate {
    pub fn set_process_name(&mut self, pid: u32, name: String) {
        self.processes.entry(pid).or_default().name = Some(name);
    }

    pub fn refresh_process_names(&mut self, names: &BTreeMap<u32, String>) {
        for (pid, state) in &mut self.processes {
            let next_name = names.get(pid);
            if state.name.as_ref() != next_name {
                state.sent_bytes = 0;
                state.received_bytes = 0;
                state.sent_samples.clear();
                state.received_samples.clear();
            }
            state.name = next_name.cloned();
        }
    }

    pub fn record(&mut self, event: CaptureEvent) {
        self.record_at(event, Duration::ZERO);
    }

    pub fn record_at(&mut self, event: CaptureEvent, now: Duration) {
        let state = self.processes.entry(event.pid).or_default();
        let (total, samples) = match event.direction {
            Direction::Sent => (&mut state.sent_bytes, &mut state.sent_samples),
            Direction::Received => (&mut state.received_bytes, &mut state.received_samples),
        };
        *total = total.saturating_add(event.bytes);
        samples.push_back((now, event.bytes));
        let window_start = now.saturating_sub(Duration::from_secs(1));
        while samples
            .front()
            .is_some_and(|(time, _)| *time < window_start)
        {
            samples.pop_front();
        }
    }

    pub fn snapshot(&mut self) -> Vec<ProcessUsage> {
        self.snapshot_at(Duration::ZERO)
    }

    pub fn snapshot_at(&mut self, now: Duration) -> Vec<ProcessUsage> {
        let window_start = now.saturating_sub(Duration::from_secs(1));
        self.processes
            .iter_mut()
            .map(|(pid, state)| {
                trim(&mut state.sent_samples, window_start);
                trim(&mut state.received_samples, window_start);
                ProcessUsage {
                    pid: *pid,
                    name: state.name.clone().unwrap_or_else(|| format!("PID {pid}")),
                    sent_bytes: state.sent_bytes,
                    received_bytes: state.received_bytes,
                    sent_per_sec: rate(&state.sent_samples),
                    received_per_sec: rate(&state.received_samples),
                }
            })
            .collect()
    }

    pub fn unattributed(adapter_bytes: u64, process_bytes: u64) -> u64 {
        adapter_bytes.saturating_sub(process_bytes)
    }
}

fn trim(samples: &mut VecDeque<(Duration, u64)>, start: Duration) {
    while samples.front().is_some_and(|(time, _)| *time < start) {
        samples.pop_front();
    }
}

fn rate(samples: &VecDeque<(Duration, u64)>) -> u64 {
    samples
        .iter()
        .fold(0u64, |sum, (_, bytes)| sum.saturating_add(*bytes))
}

#[cfg(test)]
mod tests {
    use super::{Aggregate, ProcessUsage};
    use crate::capture::{CaptureEvent, Direction};
    use std::time::Duration;

    fn event(pid: u32, direction: Direction, bytes: u64) -> CaptureEvent {
        CaptureEvent {
            pid,
            direction,
            bytes,
        }
    }

    #[test]
    fn aggregates_pid_direction_and_rate_window() {
        let mut aggregate = Aggregate::default();
        aggregate.record_at(event(42, Direction::Sent, 100), Duration::from_secs(0));
        aggregate.record_at(
            event(42, Direction::Received, 60),
            Duration::from_millis(500),
        );
        aggregate.record_at(event(42, Direction::Sent, 80), Duration::from_millis(750));
        let usage = aggregate.snapshot_at(Duration::from_secs(1));
        assert_eq!(
            usage[0],
            ProcessUsage {
                pid: 42,
                name: "PID 42".into(),
                sent_bytes: 180,
                received_bytes: 60,
                sent_per_sec: 180,
                received_per_sec: 60,
            }
        );
    }

    #[test]
    fn saturates_cumulative_totals() {
        let mut aggregate = Aggregate::default();
        aggregate.record_at(event(1, Direction::Sent, u64::MAX), Duration::ZERO);
        aggregate.record_at(event(1, Direction::Sent, 1), Duration::from_millis(1));
        assert_eq!(
            aggregate.snapshot_at(Duration::from_millis(2))[0].sent_bytes,
            u64::MAX
        );
    }

    #[test]
    fn expires_old_rate_samples_but_keeps_totals() {
        let mut aggregate = Aggregate::default();
        aggregate.record_at(event(1, Direction::Sent, 512), Duration::ZERO);
        let usage = aggregate.snapshot_at(Duration::from_secs(2));
        assert_eq!(usage[0].sent_bytes, 512);
        assert_eq!(usage[0].sent_per_sec, 0);
    }

    #[test]
    fn snapshot_uses_resolved_process_name_when_available() {
        let mut aggregate = Aggregate::default();
        aggregate.record_at(event(42, Direction::Sent, 100), Duration::ZERO);
        aggregate.set_process_name(42, "browser.exe".into());

        let usage = aggregate.snapshot_at(Duration::ZERO);
        assert_eq!(usage[0].name, "browser.exe");
    }

    #[test]
    fn unresolved_process_keeps_pid_label() {
        let mut aggregate = Aggregate::default();
        aggregate.record_at(event(42, Direction::Sent, 100), Duration::ZERO);

        let usage = aggregate.snapshot_at(Duration::ZERO);
        assert_eq!(usage[0].name, "PID 42");
    }

    #[test]
    fn refresh_removes_stale_name_when_pid_is_absent_from_process_snapshot() {
        let mut aggregate = Aggregate::default();
        aggregate.record_at(event(42, Direction::Sent, 100), Duration::ZERO);
        aggregate.set_process_name(42, "old.exe".into());
        aggregate.refresh_process_names(&std::collections::BTreeMap::new());

        let usage = aggregate.snapshot_at(Duration::ZERO);
        assert_eq!(usage[0].name, "PID 42");
    }

    #[test]
    fn pid_reuse_does_not_assign_old_totals_to_new_process_name() {
        let mut aggregate = Aggregate::default();
        aggregate.record_at(event(42, Direction::Sent, 100), Duration::ZERO);
        aggregate.refresh_process_names(&std::collections::BTreeMap::from([(
            42,
            "old.exe".to_string(),
        )]));
        aggregate.refresh_process_names(&std::collections::BTreeMap::from([(
            42,
            "new.exe".to_string(),
        )]));

        let usage = aggregate.snapshot_at(Duration::ZERO);
        assert_eq!(usage[0].name, "new.exe");
        assert_eq!(usage[0].sent_bytes, 0);
    }

    #[test]
    fn computes_unattributed_difference_without_underflow() {
        assert_eq!(Aggregate::unattributed(100, 70), 30);
        assert_eq!(Aggregate::unattributed(70, 100), 0);
    }
}
