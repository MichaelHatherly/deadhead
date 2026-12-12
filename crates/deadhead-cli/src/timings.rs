//! What a run reports of its own phases: `check --timings` sums each span's wall time into a
//! table on stderr, and `DEADHEAD_TRACE=<file>` writes a Chrome trace of every span. With
//! neither, no subscriber is installed and the scan's spans cost a disabled check each.

use std::collections::HashMap;
use std::fmt::{self, Write as _};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id};
use tracing::{Subscriber, info_span};
use tracing_chrome::{ChromeLayerBuilder, EventOrSpan, FlushGuard};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::util::SubscriberInitExt;

/// The tracing a run installed, finished once the run is done.
pub struct Tracing {
    table: Option<Arc<Table>>,
    chrome: Option<FlushGuard>,
    started: Instant,
}

/// Installs a subscriber when `timings` asks for the table or `DEADHEAD_TRACE` names a trace
/// file, and nothing otherwise.
pub fn install(timings: bool) -> Tracing {
    let trace = std::env::var_os("DEADHEAD_TRACE").filter(|v| !v.is_empty());
    let table = timings.then(|| Arc::new(Table::default()));
    let (chrome, guard) = match trace {
        Some(path) => {
            let (layer, guard) = ChromeLayerBuilder::new()
                .file(path)
                .include_args(true)
                .name_fn(Box::new(|event_or_span| match event_or_span {
                    EventOrSpan::Span(span) => span
                        .extensions()
                        .get::<Label>()
                        .map_or_else(|| span.name().to_owned(), |l| l.0.clone()),
                    EventOrSpan::Event(event) => event.metadata().name().to_owned(),
                }))
                .build();
            (Some(layer), Some(guard))
        }
        None => (None, None),
    };
    if table.is_some() || chrome.is_some() {
        tracing_subscriber::registry()
            .with(Labelling)
            .with(table.clone().map(Summing))
            .with(chrome)
            .init();
    }
    Tracing {
        table,
        chrome: guard,
        started: Instant::now(),
    }
}

impl Tracing {
    /// Flushes the trace file and prints the timings table.
    pub fn finish(self) {
        drop(self.chrome);
        if let Some(table) = self.table {
            eprint!("{}", table.render(self.started.elapsed()));
        }
    }
}

/// A span's label: the `phase` field a span names its phase by, else the span's name.
struct Label(String);

/// The layer that labels every span, ahead of the layers that read the label.
struct Labelling;

impl<S> Layer<S> for Labelling
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(id) else { return };
        let mut phase = PhaseField::default();
        attrs.record(&mut phase);
        let label = phase
            .0
            .unwrap_or_else(|| attrs.metadata().name().to_owned());
        span.extensions_mut().insert(Label(label));
    }
}

/// The `phase` field of a span's attributes, recorded as a string.
#[derive(Default)]
struct PhaseField(Option<String>);

impl Visit for PhaseField {
    fn record_str(&mut self, field: &Field, value: &str) {
        if is_phase(field) {
            self.0 = Some(value.to_owned());
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if is_phase(field) {
            self.0 = Some(format!("{value:?}"));
        }
    }
}

/// Whether `field` is the one a span names its phase by.
fn is_phase(field: &Field) -> bool {
    field.name() == "phase"
}

/// Wall time and count per span label, rows in the order their first span opened, each at
/// the depth it first opened at.
#[derive(Default)]
struct Table {
    rows: Mutex<(Vec<Row>, HashMap<String, usize>)>,
}

struct Row {
    label: String,
    depth: usize,
    wall: Duration,
    count: usize,
}

/// Where a span's time goes: its row and when it opened.
struct Open {
    row: usize,
    at: Instant,
}

impl Table {
    fn row(&self, label: String, depth: usize) -> usize {
        let mut rows = self.rows.lock().unwrap_or_else(PoisonError::into_inner);
        let (rows, index) = &mut *rows;
        *index.entry(label).or_insert_with_key(|label| {
            rows.push(Row {
                label: label.clone(),
                depth,
                wall: Duration::ZERO,
                count: 0,
            });
            rows.len() - 1
        })
    }

    fn close(&self, open: &Open) {
        let mut rows = self.rows.lock().unwrap_or_else(PoisonError::into_inner);
        let row = &mut rows.0[open.row];
        row.wall += open.at.elapsed();
        row.count += 1;
    }

    fn render(&self, total: Duration) -> String {
        let rows = self.rows.lock().unwrap_or_else(PoisonError::into_inner);
        let mut out = format!("{:<32} {:>9} {:>6}\n", "phase", "wall s", "count");
        for row in &rows.0 {
            let label = format!("{}{}", "  ".repeat(row.depth), row.label);
            let _ = writeln!(
                out,
                "{label:<32} {:>9.3} {:>6}",
                row.wall.as_secs_f64(),
                row.count
            );
        }
        let _ = writeln!(out, "{:<32} {:>9.3}", "total", total.as_secs_f64());
        out
    }
}

/// The layer that fills a [`Table`].
struct Summing(Arc<Table>);

impl<S> Layer<S> for Summing
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(&self, _: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(id) else { return };
        let label = span
            .extensions()
            .get::<Label>()
            .map_or_else(|| span.name().to_owned(), |l| l.0.clone());
        let depth = span.scope().skip(1).count();
        let row = self.0.row(label, depth);
        span.extensions_mut().insert(Open {
            row,
            at: Instant::now(),
        });
    }

    fn on_close(&self, id: Id, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(&id) else { return };
        if let Some(open) = span.extensions().get::<Open>() {
            self.0.close(open);
        }
    }
}

/// Runs `f` inside a span labelled `phase`, for the phases the CLI itself runs.
pub fn phase<T>(phase: &'static str, f: impl FnOnce() -> T) -> T {
    info_span!("cli", phase).in_scope(f)
}
