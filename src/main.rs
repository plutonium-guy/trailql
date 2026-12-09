use std::fs;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use serde::Serialize;
use trailql::diag::Located;
use trailql::{Diagnostic, Options, Schema, compile_with, prompt};

/// Trail: a small graph query language that compiles to Cypher.
#[derive(Parser)]
#[command(name = "trail", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Compile a Trail query and print the Cypher
    Compile(Input),
    /// Validate a Trail query without printing Cypher
    Check(Input),
    /// Convert a Cypher query to Trail
    FromCypher(Source),
    /// Reformat a Trail query, one clause per line
    Fmt(Source),
    /// Print the language guide (and schema) to give to a language model
    Prompt {
        /// Graph schema (JSON) to include
        #[arg(short, long, value_name = "FILE")]
        schema: Option<PathBuf>,
        #[command(flatten)]
        allow: Allow,
    },
}

/// What a query may do beyond reading. Everything is off unless asked for.
#[derive(Args)]
struct Allow {
    /// Permit clauses that change data (create, link, merge, set, remove, delete, foreach)
    #[arg(long)]
    allow_write: bool,
    /// Permit `call`; procedures are not checked and may change data
    #[arg(long)]
    allow_call: bool,
    /// Permit `load csv`, which makes the database server read a file or URL
    #[arg(long)]
    allow_load: bool,
    /// Permit schema commands (create/drop/show indexes and constraints)
    #[arg(long)]
    allow_schema: bool,
    /// Permit everything above
    #[arg(long)]
    allow_all: bool,
}

impl Allow {
    fn options(&self) -> Options {
        Options {
            allow_write: self.allow_write || self.allow_all,
            allow_call: self.allow_call || self.allow_all,
            allow_load: self.allow_load || self.allow_all,
            allow_schema: self.allow_schema || self.allow_all,
        }
    }
}

/// Where the query text comes from.
#[derive(Args)]
struct Source {
    /// Query file; reads standard input when omitted
    file: Option<PathBuf>,
    /// Query text given inline
    #[arg(
        short = 'e',
        long = "expr",
        value_name = "QUERY",
        conflicts_with = "file"
    )]
    expr: Option<String>,
    /// Print the result, including errors, as JSON on standard output
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct Input {
    #[command(flatten)]
    source: Source,
    /// Graph schema (JSON): enables name, type and direction checks
    #[arg(short, long, value_name = "FILE")]
    schema: Option<PathBuf>,
    #[command(flatten)]
    allow: Allow,
}

#[derive(Serialize)]
struct Report {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    cypher: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    trail: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    errors: Vec<Located>,
}

/// Exit status: 0 success, 1 the query has errors, 2 the tool could not run.
fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Compile(input) => compile(input, true),
        Command::Check(input) => compile(input, false),
        Command::FromCypher(source) => convert(source, trailql::to_trail),
        Command::Fmt(source) => convert(source, trailql::format),
        Command::Prompt { schema, allow } => load_schema(schema)
            .and_then(|s| print(&prompt::render(s.as_ref(), allow.options())).map(|()| true)),
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(message) => {
            eprintln!("trail: {message}");
            ExitCode::from(2)
        }
    }
}

fn read(source: &Source) -> Result<(String, String), String> {
    match (&source.expr, &source.file) {
        (Some(text), _) => Ok((text.clone(), "<query>".to_string())),
        (None, Some(path)) => {
            let text = fs::read_to_string(path)
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            Ok((text, path.display().to_string()))
        }
        (None, None) => {
            let mut text = String::new();
            io::stdin()
                .read_to_string(&mut text)
                .map_err(|e| format!("cannot read standard input: {e}"))?;
            Ok((text, "<stdin>".to_string()))
        }
    }
}

/// Prints an outcome as text or JSON. Returns whether it was a success.
fn report(
    outcome: Result<Report, Vec<Diagnostic>>,
    src: &str,
    origin: &str,
    json: bool,
) -> Result<bool, String> {
    let ok = outcome.is_ok();
    if json {
        let report = outcome.unwrap_or_else(|errors| Report {
            ok: false,
            cypher: None,
            trail: None,
            errors: errors.iter().map(|e| e.locate(src)).collect(),
        });
        let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
        print(&format!("{text}\n"))?;
        return Ok(ok);
    }
    match outcome {
        Ok(report) => {
            if let Some(text) = report.cypher.or(report.trail) {
                print(&format!("{text}\n"))?;
            }
        }
        Err(errors) => {
            let rendered: Vec<String> = errors.iter().map(|e| e.render(src, origin)).collect();
            eprint!("{}", rendered.join("\n"));
        }
    }
    Ok(ok)
}

/// Trail to Cypher. Returns whether the query was valid.
fn compile(input: Input, show_cypher: bool) -> Result<bool, String> {
    let schema = load_schema(input.schema)?;
    let (src, origin) = read(&input.source)?;
    let outcome = compile_with(&src, schema.as_ref(), input.allow.options()).map(|cypher| Report {
        ok: true,
        cypher: show_cypher.then_some(cypher),
        trail: None,
        errors: Vec::new(),
    });
    report(outcome, &src, &origin, input.source.json)
}

/// Anything that produces Trail text: conversion from Cypher, formatting.
fn convert(
    source: Source,
    produce: fn(&str) -> Result<String, Vec<Diagnostic>>,
) -> Result<bool, String> {
    let (src, origin) = read(&source)?;
    let outcome = produce(&src).map(|trail| Report {
        ok: true,
        cypher: None,
        trail: Some(trail),
        errors: Vec::new(),
    });
    report(outcome, &src, &origin, source.json)
}

fn load_schema(path: Option<PathBuf>) -> Result<Option<Schema>, String> {
    let Some(path) = path else {
        return Ok(None);
    };
    let text =
        fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    Schema::from_json(&text)
        .map(Some)
        .map_err(|e| format!("invalid schema {}: {e}", path.display()))
}

fn print(text: &str) -> Result<(), String> {
    let mut out = io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => Ok(()),
        // The reader went away (e.g. `trail prompt | head`): not our failure.
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        Err(e) => Err(format!("cannot write output: {e}")),
    }
}
