use std::collections::HashMap;

use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct AdapterUsage {
    pub sent_bytes: u64,
    pub received_bytes: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InterfaceCounter {
    pub interface_id: u32,
    pub sent_bytes: u64,
    pub received_bytes: u64,
}

#[derive(Debug, Default)]
pub struct AdapterTracker {
    previous: HashMap<u32, InterfaceCounter>,
    usage: AdapterUsage,
}

impl AdapterTracker {
    pub fn sample(&mut self, current: &[InterfaceCounter]) -> AdapterUsage {
        let mut delta = AdapterUsage::default();

        for &counter in current {
            if let Some(previous) = self.previous.insert(counter.interface_id, counter) {
                delta.sent_bytes =
                    delta
                        .sent_bytes
                        .saturating_add(if counter.sent_bytes >= previous.sent_bytes {
                            counter.sent_bytes - previous.sent_bytes
                        } else {
                            counter.sent_bytes
                        });
                delta.received_bytes = delta.received_bytes.saturating_add(
                    if counter.received_bytes >= previous.received_bytes {
                        counter.received_bytes - previous.received_bytes
                    } else {
                        counter.received_bytes
                    },
                );
            }
        }

        self.previous.retain(|interface_id, _| {
            current
                .iter()
                .any(|counter| counter.interface_id == *interface_id)
        });
        self.usage.sent_bytes = self.usage.sent_bytes.saturating_add(delta.sent_bytes);
        self.usage.received_bytes = self
            .usage
            .received_bytes
            .saturating_add(delta.received_bytes);
        self.usage
    }
}

pub fn adapter_counters() -> Result<Vec<InterfaceCounter>, String> {
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        let result = GetIfTable2(&mut table);
        if result.0 != 0 {
            return Err(format!("GetIfTable2 failed: {}", result.0));
        }
        if table.is_null() {
            return Err("GetIfTable2 returned an empty table".into());
        }
        let rows =
            std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        let counters = rows
            .iter()
            .map(|row| InterfaceCounter {
                interface_id: row.InterfaceIndex,
                sent_bytes: row.OutOctets,
                received_bytes: row.InOctets,
            })
            .collect();
        FreeMibTable(table.cast());
        Ok(counters)
    }
}

pub fn adapter_usage() -> Result<AdapterUsage, String> {
    let counters = adapter_counters()?;
    Ok(counters
        .iter()
        .fold(AdapterUsage::default(), |mut sum, counter| {
            sum.sent_bytes = sum.sent_bytes.saturating_add(counter.sent_bytes);
            sum.received_bytes = sum.received_bytes.saturating_add(counter.received_bytes);
            sum
        }))
}

#[cfg(test)]
mod tests {
    use super::{AdapterTracker, InterfaceCounter};

    fn sample(interface_id: u32, sent_bytes: u64, received_bytes: u64) -> InterfaceCounter {
        InterfaceCounter {
            interface_id,
            sent_bytes,
            received_bytes,
        }
    }

    #[test]
    fn first_sample_excludes_bytes_accumulated_before_capture_started() {
        let mut tracker = AdapterTracker::default();
        let usage = tracker.sample(&[sample(7, 5_000, 9_000)]);
        assert_eq!(usage.sent_bytes, 0);
        assert_eq!(usage.received_bytes, 0);
    }

    #[test]
    fn reports_only_new_bytes_since_previous_sample() {
        let mut tracker = AdapterTracker::default();
        tracker.sample(&[sample(7, 5_000, 9_000)]);
        let usage = tracker.sample(&[sample(7, 5_400, 9_750)]);
        assert_eq!(usage.sent_bytes, 400);
        assert_eq!(usage.received_bytes, 750);
    }

    #[test]
    fn handles_counter_reset_without_underflow() {
        let mut tracker = AdapterTracker::default();
        tracker.sample(&[sample(7, 5_000, 9_000)]);
        let usage = tracker.sample(&[sample(7, 100, 250)]);
        assert_eq!(usage.sent_bytes, 100);
        assert_eq!(usage.received_bytes, 250);
    }

    #[test]
    fn accumulates_deltas_since_monitoring_started() {
        let mut tracker = AdapterTracker::default();
        tracker.sample(&[sample(7, 5_000, 9_000)]);
        tracker.sample(&[sample(7, 5_100, 9_250)]);
        let usage = tracker.sample(&[sample(7, 5_200, 9_500)]);

        assert_eq!(usage.sent_bytes, 200);
        assert_eq!(usage.received_bytes, 500);
    }

    #[test]
    fn new_interface_establishes_baseline_without_historical_spike() {
        let mut tracker = AdapterTracker::default();
        tracker.sample(&[sample(7, 5_000, 9_000)]);
        let usage = tracker.sample(&[sample(7, 5_400, 9_750), sample(9, 60_000, 80_000)]);
        assert_eq!(usage.sent_bytes, 400);
        assert_eq!(usage.received_bytes, 750);
    }
}
