use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use windows::Win32::System::Diagnostics::Etw::{
    CloseTrace, ControlTraceW, EVENT_RECORD, EVENT_TRACE_CONTROL_QUERY, EVENT_TRACE_CONTROL_STOP,
    EVENT_TRACE_FLAG_NETWORK_TCPIP, EVENT_TRACE_LOGFILEW, EVENT_TRACE_PROPERTIES,
    EVENT_TRACE_REAL_TIME_MODE, EVENT_TRACE_SYSTEM_LOGGER_MODE, KERNEL_LOGGER_NAME, OpenTraceW,
    PROCESS_TRACE_MODE_EVENT_RECORD, PROCESS_TRACE_MODE_REAL_TIME, ProcessTrace, StartTraceW,
    SystemTraceControlGuid, TcpIpGuid, UdpIpGuid, WNODE_FLAG_TRACED_GUID,
};
use windows::core::GUID;

use crate::capture_control;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Received,
    Sent,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CaptureEvent {
    pub pid: u32,
    pub direction: Direction,
    pub bytes: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LossCounters {
    pub events_lost: u32,
    pub buffers_lost: u32,
    pub query_failed: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CaptureMessage {
    Event(CaptureEvent),
    Loss(LossCounters),
    Stopped(LossCounters),
    Error(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CaptureError(pub String);

pub struct Capture;

impl Capture {
    pub fn start() -> Result<Receiver<CaptureMessage>, CaptureError> {
        capture_control::reset_stop_request();
        let (sender, receiver) = mpsc::channel();
        thread::Builder::new()
            .name("netscope-etw".into())
            .spawn(move || run_collector(sender))
            .map_err(|error| CaptureError(format!("Cannot start collector thread: {error}")))?;
        Ok(receiver)
    }
}

fn run_collector(sender: Sender<CaptureMessage>) {
    let mut properties = vec![0u64; (std::mem::size_of::<EVENT_TRACE_PROPERTIES>() + 64) / 8];
    let props = properties.as_mut_ptr().cast::<EVENT_TRACE_PROPERTIES>();
    let props_size = std::mem::size_of::<EVENT_TRACE_PROPERTIES>() as u32;

    unsafe {
        (*props).Wnode.BufferSize = (properties.len() * 8) as u32;
        (*props).Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        (*props).Wnode.Guid = SystemTraceControlGuid;
        (*props).Wnode.ClientContext = 1;
        (*props).BufferSize = 64;
        (*props).MinimumBuffers = 4;
        (*props).MaximumBuffers = 16;
        (*props).LogFileMode = EVENT_TRACE_REAL_TIME_MODE | EVENT_TRACE_SYSTEM_LOGGER_MODE;
        (*props).EnableFlags = EVENT_TRACE_FLAG_NETWORK_TCPIP;
        (*props).LoggerNameOffset = props_size;

        let mut session = Default::default();
        let result = StartTraceW(&mut session, KERNEL_LOGGER_NAME, props);
        if result.0 != 0 {
            let _ = sender.send(CaptureMessage::Error(format!(
                "StartTraceW failed: {}",
                result.0
            )));
            return;
        }

        let mut logger = EVENT_TRACE_LOGFILEW::default();
        logger.LoggerName = windows::core::PWSTR(KERNEL_LOGGER_NAME.0 as *mut u16);
        logger.Anonymous1.ProcessTraceMode =
            PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
        logger.Anonymous2.EventRecordCallback = Some(on_event);
        let trace = OpenTraceW(&mut logger);
        if trace.Value == u64::MAX {
            let error = std::io::Error::last_os_error();
            let _ = ControlTraceW(session, KERNEL_LOGGER_NAME, props, EVENT_TRACE_CONTROL_STOP);
            let _ = sender.send(CaptureMessage::Error(format!("OpenTraceW failed: {error}")));
            return;
        }

        let trace_sender = sender.clone();
        let consumer = thread::Builder::new()
            .name("netscope-etw-consumer".into())
            .spawn(move || {
                CALLBACK_SENDER.with(|slot| slot.set(&trace_sender as *const _ as *mut _));
                let result = ProcessTrace(&[trace], None, None);
                CALLBACK_SENDER.with(|slot| slot.set(std::ptr::null_mut()));
                result
            });

        let Ok(consumer) = consumer else {
            let _ = CloseTrace(trace);
            let _ = ControlTraceW(session, KERNEL_LOGGER_NAME, props, EVENT_TRACE_CONTROL_STOP);
            let _ = sender.send(CaptureMessage::Error(
                "Cannot start ETW consumer thread".into(),
            ));
            return;
        };

        let mut last_loss = LossCounters {
            events_lost: 0,
            buffers_lost: 0,
            query_failed: false,
        };
        loop {
            let query = ControlTraceW(
                session,
                KERNEL_LOGGER_NAME,
                props,
                EVENT_TRACE_CONTROL_QUERY,
            );
            if query.0 == 0 {
                let loss = LossCounters {
                    events_lost: (*props).EventsLost,
                    buffers_lost: (*props).RealTimeBuffersLost,
                    query_failed: false,
                };
                if loss != last_loss {
                    last_loss = loss;
                    let _ = sender.send(CaptureMessage::Loss(loss));
                }
            } else {
                let loss = LossCounters {
                    events_lost: last_loss.events_lost,
                    buffers_lost: last_loss.buffers_lost,
                    query_failed: true,
                };
                if !last_loss.query_failed {
                    last_loss = loss;
                    let _ = sender.send(CaptureMessage::Loss(loss));
                }
            }
            if capture_control::stop_requested() {
                let _ = ControlTraceW(session, KERNEL_LOGGER_NAME, props, EVENT_TRACE_CONTROL_STOP);
                break;
            }
            thread::sleep(Duration::from_millis(250));
        }

        let result = consumer.join();
        let _ = CloseTrace(trace);
        let query = ControlTraceW(
            session,
            KERNEL_LOGGER_NAME,
            props,
            EVENT_TRACE_CONTROL_QUERY,
        );
        let final_loss = if query.0 == 0 {
            LossCounters {
                events_lost: (*props).EventsLost,
                buffers_lost: (*props).RealTimeBuffersLost,
                query_failed: false,
            }
        } else {
            LossCounters {
                events_lost: last_loss.events_lost,
                buffers_lost: last_loss.buffers_lost,
                query_failed: true,
            }
        };
        capture_control::take_stop_request();
        if let Ok(result) = result {
            if result.0 != 0 {
                let _ = sender.send(CaptureMessage::Error(format!(
                    "ProcessTrace stopped: {}",
                    result.0
                )));
            } else {
                let _ = sender.send(CaptureMessage::Stopped(final_loss));
            }
        } else {
            let _ = sender.send(CaptureMessage::Error("ETW consumer thread panicked".into()));
        }
    }
}

thread_local! {
    static CALLBACK_SENDER: std::cell::Cell<*mut Sender<CaptureMessage>> = const { std::cell::Cell::new(std::ptr::null_mut()) };
}

unsafe extern "system" fn on_event(record: *mut EVENT_RECORD) {
    if record.is_null() {
        return;
    }
    let record = unsafe { &*record };
    let provider = &record.EventHeader.ProviderId;
    let opcode = record.EventHeader.EventDescriptor.Opcode;
    let len = record.UserDataLength as usize;
    if len == 0 || record.UserData.is_null() {
        return;
    }
    let payload = unsafe { std::slice::from_raw_parts(record.UserData.cast::<u8>(), len) };
    if let Some((pid, direction, bytes)) = decode_network_event(provider, opcode, payload) {
        CALLBACK_SENDER.with(|slot| {
            let sender = slot.get();
            if !sender.is_null() {
                let _ = unsafe { &*sender }.send(CaptureMessage::Event(CaptureEvent {
                    pid,
                    direction,
                    bytes,
                }));
            }
        });
    }
}

fn decode_network_event(
    provider: &GUID,
    opcode: u8,
    payload: &[u8],
) -> Option<(u32, Direction, u64)> {
    if provider == &TcpIpGuid {
        parse_tcp(opcode, payload)
    } else if provider == &UdpIpGuid {
        parse_udp(opcode, payload)
    } else {
        None
    }
}

fn parse_tcp(opcode: u8, payload: &[u8]) -> Option<(u32, Direction, u64)> {
    parse_pid_size(direction(opcode)?, payload)
}

fn parse_udp(opcode: u8, payload: &[u8]) -> Option<(u32, Direction, u64)> {
    parse_pid_size(direction(opcode)?, payload)
}

fn direction(opcode: u8) -> Option<Direction> {
    match opcode {
        10 | 26 => Some(Direction::Sent),
        11 | 27 => Some(Direction::Received),
        _ => None,
    }
}

fn parse_pid_size(direction: Direction, payload: &[u8]) -> Option<(u32, Direction, u64)> {
    let pid = u32::from_le_bytes(payload.get(..4)?.try_into().ok()?);
    let size = u32::from_le_bytes(payload.get(4..8)?.try_into().ok()?);
    Some((pid, direction, u64::from(size)))
}

#[cfg(test)]
mod tests {
    use super::{
        CaptureMessage, Direction, LossCounters, decode_network_event, parse_tcp, parse_udp,
    };
    use windows::core::GUID;

    #[test]
    fn loss_message_preserves_cumulative_counters() {
        assert_eq!(
            CaptureMessage::Loss(LossCounters {
                events_lost: 3,
                buffers_lost: 2,
                query_failed: false,
            }),
            CaptureMessage::Loss(LossCounters {
                events_lost: 3,
                buffers_lost: 2,
                query_failed: false,
            })
        );
    }

    #[test]
    fn ignores_events_from_unrelated_providers() {
        let payload = [42u32.to_le_bytes(), 1200u32.to_le_bytes()].concat();
        assert_eq!(decode_network_event(&GUID::zeroed(), 10, &payload), None);
    }

    #[test]
    fn decodes_tcp_and_udp_payload_prefixes() {
        let payload = [42u32.to_le_bytes(), 1200u32.to_le_bytes()].concat();
        assert_eq!(parse_tcp(10, &payload), Some((42, Direction::Sent, 1200)));
        assert_eq!(
            parse_udp(11, &payload),
            Some((42, Direction::Received, 1200))
        );
        assert_eq!(
            decode_network_event(&super::TcpIpGuid, 26, &payload),
            Some((42, Direction::Sent, 1200))
        );
    }

    #[test]
    fn rejects_unknown_opcode_and_short_payload() {
        assert_eq!(parse_tcp(12, &[42; 8]), None);
        assert_eq!(parse_udp(10, &[42; 7]), None);
    }
}
