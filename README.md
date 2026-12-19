# NetScope

Local Windows network-usage monitor built with Rust. NetScope displays observed TCP/UDP byte events by process, plus adapter-counter deltas and an explicit unattributed difference. It does not capture packet contents or send data off-device.

## Requirements

- Windows 10 or newer for the default Rust Windows target. Microsoft documents classic TcpIp/UdpIp events on older releases, but this binary has not been validated on them.
- Rust toolchain compatible with edition 2024.
- Elevated terminal may be required to start the NT Kernel Logger session. If ETW denies access or another system logger prevents startup, NetScope reports the Windows error and exits without sample data.

## Build and run

```powershell
cargo test --locked
cargo run --release
```

Run from an elevated PowerShell terminal if ETW reports access denied. Press Ctrl+C to exit.

## What the numbers mean

- Per-process counts use the PID and packet `size` fields in classic NT Kernel Logger TCP/IP events. The dashboard labels them as observed payload sizes, not guaranteed wire-byte totals.
- Adapter counters use `MIB_IF_ROW2.InOctets` and `OutOctets`; NetScope establishes a baseline at startup and sums later counter deltas. First sample excludes bytes accumulated before monitoring began.
- Unattributed values are adapter deltas minus observed process-event totals, clamped to zero. They are a visible comparison, not proof that all residual bytes belong to one cause.
- Process names come from a periodically refreshed Tool Help process snapshot. If process lookup fails or a PID is no longer present, the row falls back to `PID <id>`. A PID reused during one run can mix counts from different process instances.
- Interface counter reset is treated as a fresh count from zero. New interfaces establish their own baseline; disappeared interfaces are removed from tracker state.
- ETW collection failures are printed as errors. During monitoring, the collector queries cumulative ETW loss counters and marks the dashboard degraded when they increase. Ctrl+C requests a collector-owned stop; the dashboard reports final queried loss counters before exit. The dashboard does not guarantee complete coverage.

Known coverage gaps include VPN/virtual adapters, loopback and kernel/system traffic, ETW buffer loss, process exits/PID reuse, and differences between ETW packet sizes and adapter-level octets. Adapter and process counters may not match by design.

## Privacy and scope

All aggregation stays in process memory and is discarded on exit. NetScope does not collect packet payloads, inspect or decrypt content, write traffic history, contact a server, or change firewall rules. It installs no service or driver and does not persist across reboots.

## Microsoft references

Documentation consulted 2026-12-18; pages below list their own update dates:

- [TcpIp class](https://learn.microsoft.com/en-us/windows/win32/etw/tcpip) — updated 2021-04-27. Documents the TcpIp provider GUID, `EVENT_TRACE_FLAG_NETWORK_TCPIP`, IPv4/IPv6 event types and payload `ProcessId` attribution; warns ETW header PID/TID may not identify originating process.
- [UdpIp class](https://learn.microsoft.com/en-us/windows/win32/etw/udpip) — updated 2021-04-27. Documents UDP provider GUID and send/receive event types.
- [TCP IPv4 send](https://learn.microsoft.com/en-us/windows/win32/etw/tcpip-sendipv4), [TCP IPv4 receive](https://learn.microsoft.com/en-us/windows/win32/etw/tcpip-typegroup1), [TCP IPv6 send](https://learn.microsoft.com/en-us/windows/win32/etw/tcpip-sendipv6), [TCP IPv6 receive](https://learn.microsoft.com/en-us/windows/win32/etw/tcpip-typegroup3) — updated 2021-01-07. Document leading `uint32 PID; uint32 size;` fields.
- [UDP IPv4 events](https://learn.microsoft.com/en-us/windows/win32/etw/udpip-typegroup1), [UDP IPv6 events](https://learn.microsoft.com/en-us/windows/win32/etw/udpip-typegroup2) — updated 2021-01-07. Document leading `uint32 PID; uint32 size;` fields.
- [EVENT_TRACE_PROPERTIES](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/ns-evntrace-event_trace_properties) — documents `EventsLost`, `RealTimeBuffersLost`, and kernel-logger `EnableFlags` behavior.
- [GetIfTable2](https://learn.microsoft.com/en-us/windows/win32/api/netioapi/nf-netioapi-getiftable2) and [MIB_IF_ROW2](https://learn.microsoft.com/en-us/windows/win32/api/netioapi/ns-netioapi-mib_if_row2) — document adapter-table retrieval and octet counters.
- [CreateToolhelp32Snapshot](https://learn.microsoft.com/en-us/windows/win32/api/tlhelp32/nf-tlhelp32-createtoolhelp32snapshot), [PROCESSENTRY32W](https://learn.microsoft.com/en-us/windows/win32/api/tlhelp32/ns-tlhelp32-processentry32w) — document process snapshot/name lookup.

The event payload parser is covered by synthetic tests shaped from Microsoft’s simplified MOF schemas; it has not yet been validated against captured live ETW fixtures. Treat attribution and coverage as best-effort until tested on the target machine.
