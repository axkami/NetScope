use std::io::{self, Write};

use crate::adapter::AdapterUsage;
use crate::aggregate::{Aggregate, ProcessUsage};

pub fn render(
    processes: &[ProcessUsage],
    adapter: AdapterUsage,
    capture_state: &str,
) -> io::Result<()> {
    render_to(&mut io::stdout().lock(), processes, adapter, capture_state)
}

fn render_to(
    output: &mut impl Write,
    processes: &[ProcessUsage],
    adapter: AdapterUsage,
    capture_state: &str,
) -> io::Result<()> {
    write!(
        output,
        "\x1b[2J\x1b[HNetScope | observed process traffic; adapter counters include unattributed traffic\n"
    )?;
    writeln!(output, "Capture: {capture_state}")?;
    writeln!(
        output,
        "Adapter  ↓ {}    ↑ {}",
        bytes(adapter.received_bytes),
        bytes(adapter.sent_bytes)
    )?;
    let received = processes
        .iter()
        .fold(0u64, |sum, p| sum.saturating_add(p.received_bytes));
    let sent = processes
        .iter()
        .fold(0u64, |sum, p| sum.saturating_add(p.sent_bytes));
    writeln!(
        output,
        "Unattributed  ↓ {}    ↑ {}",
        bytes(Aggregate::unattributed(adapter.received_bytes, received)),
        bytes(Aggregate::unattributed(adapter.sent_bytes, sent))
    )?;
    writeln!(output)?;
    writeln!(
        output,
        "PID     PROCESS                 DOWN TOTAL     UP TOTAL       DOWN/s       UP/s"
    )?;
    let mut sorted = processes.to_vec();
    sorted.sort_by_key(|p| std::cmp::Reverse(p.sent_per_sec.saturating_add(p.received_per_sec)));
    for p in sorted.iter().take(30) {
        writeln!(
            output,
            "{:<7} {:<23} {:>12} {:>12} {:>12} {:>12}",
            p.pid,
            p.name,
            bytes(p.received_bytes),
            bytes(p.sent_bytes),
            bytes(p.received_per_sec),
            bytes(p.sent_per_sec)
        )?;
    }
    if processes.is_empty() {
        writeln!(output, "No process events observed yet.")?;
    }
    writeln!(
        output,
        "\nRefreshes every second. Bytes are ETW-reported payload sizes, not guaranteed wire totals."
    )?;
    output.flush()
}

fn bytes(value: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut size = value as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    format!("{size:.1} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::{bytes, render_to};
    use crate::adapter::AdapterUsage;

    #[test]
    fn renders_collection_status_for_empty_state() {
        let mut output = Vec::new();
        render_to(&mut output, &[], AdapterUsage::default(), "running").unwrap();
        assert!(
            String::from_utf8(output)
                .unwrap()
                .contains("Capture: running")
        );
    }

    #[test]
    fn renders_adapter_totals_and_unattributed_usage_for_empty_process_list() {
        let mut output = Vec::new();
        render_to(
            &mut output,
            &[],
            AdapterUsage {
                sent_bytes: 4096,
                received_bytes: 2048,
            },
            "running",
        )
        .unwrap();
        let output = String::from_utf8(output).unwrap();
        assert!(output.contains("Adapter  ↓ 2.0 KiB    ↑ 4.0 KiB"));
        assert!(output.contains("Unattributed  ↓ 2.0 KiB    ↑ 4.0 KiB"));
        assert!(output.contains("No process events observed yet."));
    }

    #[test]
    fn formats_readable_byte_units() {
        assert_eq!(bytes(0), "0.0 B");
        assert_eq!(bytes(1536), "1.5 KiB");
        assert_eq!(bytes(1_048_576), "1.0 MiB");
    }
}
