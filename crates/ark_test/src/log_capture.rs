//
// log_capture.rs
//
// Copyright (C) 2026 Posit Software, PBC. All rights reserved.
//
//

use std::sync::Mutex;
use std::time::Duration;
use std::time::Instant;

static MESSAGES: Mutex<Vec<String>> = Mutex::new(Vec::new());
static LOGGER: CapturingLogger = CapturingLogger;

struct CapturingLogger;

impl log::Log for CapturingLogger {
    fn enabled(&self, _metadata: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        MESSAGES.lock().unwrap().push(record.args().to_string());
    }

    fn flush(&self) {}
}

/// Install a process-wide capture of `log` crate records.
///
/// `log`'s global logger can only be set once per process, so call this at
/// most once. Production code never installs a logger, so this is safe from
/// a single test as long as `nextest` runs it in its own process.
pub fn install_log_capture() {
    log::set_logger(&LOGGER).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
}

/// Install a process-wide capture of `tracing` spans and events, into the same
/// records as [`install_log_capture()`]. A span is captured when it is created,
/// as `span <name>; <field>=<value> ...`, and again when a field is recorded
/// later; an event as its fields. Covers every thread, the kernel's included.
///
/// Like `log`'s, the global subscriber can only be set once per process. While
/// it is set, `tracing` no longer forwards spans to the `log` crate.
pub fn install_trace_capture() {
    use tracing_subscriber::layer::SubscriberExt;

    let subscriber = tracing_subscriber::registry().with(CapturingLayer);
    tracing::subscriber::set_global_default(subscriber).unwrap();
}

struct CapturingLayer;

impl<S> tracing_subscriber::Layer<S> for CapturingLayer
where
    S: tracing::Subscriber,
{
    fn on_new_span(
        &self,
        attrs: &tracing::span::Attributes<'_>,
        _id: &tracing::span::Id,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let mut fields = FieldsVisitor(format!("span {};", attrs.metadata().name()));
        attrs.record(&mut fields);
        MESSAGES.lock().unwrap().push(fields.0);
    }

    fn on_record(
        &self,
        _id: &tracing::span::Id,
        values: &tracing::span::Record<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let mut fields = FieldsVisitor(String::from("span record;"));
        values.record(&mut fields);
        MESSAGES.lock().unwrap().push(fields.0);
    }

    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let mut fields = FieldsVisitor(String::from("event;"));
        event.record(&mut fields);
        MESSAGES.lock().unwrap().push(fields.0);
    }
}

struct FieldsVisitor(String);

impl tracing::field::Visit for FieldsVisitor {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.push_str(&format!(" {}={:?}", field.name(), value));
    }
}

/// Wait for a captured record containing `substring`.
#[track_caller]
pub fn wait_for_captured_log(substring: &str, timeout: Duration) {
    let deadline = Instant::now() + timeout;

    loop {
        if MESSAGES
            .lock()
            .unwrap()
            .iter()
            .any(|message| message.contains(substring))
        {
            return;
        }

        if Instant::now() >= deadline {
            panic!("No captured log message containing {substring:?} within {timeout:?}");
        }

        std::thread::sleep(Duration::from_millis(10));
    }
}

/// All captured records so far, in the order they were logged.
pub fn captured_logs() -> Vec<String> {
    MESSAGES.lock().unwrap().clone()
}
