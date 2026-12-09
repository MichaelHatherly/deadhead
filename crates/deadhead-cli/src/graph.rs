//! `deadhead graph`: one of the scan's graphs as a mermaid flowchart on stdout. Redirect it
//! to a `.mmd` file to keep it.

use anyhow::Result;
use clap::ValueEnum;
use deadhead_core::{
    Focus, Granularity, GraphKind, GraphRequest, MERMAID_MAX_EDGES, MERMAID_MAX_TEXT_SIZE, mermaid,
    render_load,
};
use deadhead_grammars::Registry;

use crate::options::{FocusArg, GraphArgs};
use crate::scan::Scan;
use crate::stdout;

pub fn run(args: &GraphArgs) -> Result<bool> {
    let kind = GraphKind::from_view(&value_name(&args.view), args.base.clone())?;
    let scan = Scan::new(&args.paths, &args.config, args.trust_repo, args.no_cache)?;
    let granularity = Granularity::from_name(&value_name(&args.granularity))?;
    let request = GraphRequest {
        scan: scan.request(args.threads),
        kind,
        granularity,
        focus: match args.focus {
            FocusArg::Auto => Focus::Auto,
            FocusArg::All => Focus::All,
            FocusArg::Findings => Focus::Findings,
        },
        context: args.context,
    };
    let text = mermaid(&request, &Registry::new())?;
    scan.finish();
    if let Some(warning) = render_warning(&text, granularity) {
        eprintln!("warning: {warning}");
    }
    stdout::print(&text)?;
    Ok(true)
}

/// Why a default mermaid renderer will refuse `text`, and the way round it, when it will.
fn render_warning(text: &str, granularity: Granularity) -> Option<String> {
    let load = render_load(text)?;
    let fix = match granularity {
        Granularity::Unit => "draw it with `--granularity file`",
        Granularity::File => "narrow the paths",
    };
    Some(format!(
        "the diagram is {} characters with {} links, past mermaid's default renderer limits \
         (maxTextSize {MERMAID_MAX_TEXT_SIZE}, maxEdges {MERMAID_MAX_EDGES}); {fix}, or raise \
         both limits in the renderer's config",
        load.chars, load.links
    ))
}

/// The name clap reads `value` from, which is the name core parses it by.
fn value_name(value: &impl ValueEnum) -> String {
    value
        .to_possible_value()
        .expect("no graph option value is skipped")
        .get_name()
        .to_owned()
}
