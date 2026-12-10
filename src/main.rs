use std::fs;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};
use serde::Serialize;
use trailql::diag::Located;
use trailql::{Diagnostic, Dialect, Options, Schema, compile_with, prompt};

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
    /// Read the schema from a running Neo4j database and print it as JSON
    Schema(Live),
}

/// Where the database is. The password is read from the environment so
/// that it does not end up in the shell history.
#[derive(Args)]
struct Live {
    /// The database's HTTP address
    #[arg(long, default_value = "http://localhost:7474")]
    url: String,
    #[arg(long, default_value = "neo4j")]
    database: String,
    #[arg(long, default_value = "neo4j")]
    user: String,
    /// Environment variable holding the password; unset means no login
    #[arg(long, value_name = "VAR", default_value = "NEO4J_PASSWORD")]
    password_env: String,
    /// Look at no more than this many relationships to learn which labels
    /// each type connects (default: all of them)
    #[arg(long, value_name = "N")]
    sample: Option<u64>,
}

#[derive(Clone, Copy, ValueEnum)]
enum Target {
    Neo4j,
    Memgraph,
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
            dialect: Dialect::Neo4j,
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
    /// The database the Cypher is for
    #[arg(long, value_enum, default_value = "neo4j")]
    dialect: Target,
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
        Command::Schema(live) => schema_from(live),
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
    let options = Options {
        dialect: match input.dialect {
            Target::Neo4j => Dialect::Neo4j,
            Target::Memgraph => Dialect::Memgraph,
        },
        ..input.allow.options()
    };
    let outcome = compile_with(&src, schema.as_ref(), options).map(|cypher| Report {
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

#[cfg(not(feature = "live"))]
fn schema_from(_: Live) -> Result<bool, String> {
    Err("this build cannot reach a database: it was built without the `live` feature".to_string())
}

/// Asks the database what it holds and prints a schema file for it.
#[cfg(feature = "live")]
fn schema_from(live: Live) -> Result<bool, String> {
    use trailql::introspect::{self, EndsRow, PropRow};

    let strings = |v: &serde_json::Value| -> Vec<String> {
        v.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    };
    let props = |rows: Vec<Vec<serde_json::Value>>, one_owner: bool| -> Vec<PropRow> {
        rows.iter()
            .filter(|row| row.len() == 3)
            .map(|row| PropRow {
                owners: if one_owner {
                    row[0].as_str().map(String::from).into_iter().collect()
                } else {
                    strings(&row[0])
                },
                name: row[1].as_str().map(String::from),
                types: strings(&row[2]),
            })
            .collect()
    };

    let nodes = props(run(&live, introspect::NODE_PROPS)?, false);
    let rels = props(run(&live, introspect::REL_PROPS)?, true);
    let ends: Vec<EndsRow> = run(&live, &introspect::ends_query(live.sample))?
        .iter()
        .filter(|row| row.len() == 3)
        .map(|row| EndsRow {
            from: strings(&row[0]),
            ty: row[1].as_str().unwrap_or_default().to_string(),
            to: strings(&row[2]),
        })
        .collect();

    let schema = introspect::schema(&nodes, &rels, &ends);
    for edge in introspect::self_joins(&schema) {
        eprintln!(
            "trail: {0} joins {1} to {1}; add \"roles\": {{\"from\": ..., \"to\": ...}} to it so its direction can be checked",
            edge.ty, edge.from
        );
    }
    let text = serde_json::to_string_pretty(&schema).map_err(|e| e.to_string())?;
    print(&format!("{text}\n"))?;
    Ok(true)
}

/// Runs one query over Neo4j's HTTP API and returns its rows.
#[cfg(feature = "live")]
fn run(live: &Live, query: &str) -> Result<Vec<Vec<serde_json::Value>>, String> {
    let base = live.url.trim_end_matches('/');
    let login = std::env::var(&live.password_env).ok().map(|password| {
        format!(
            "Basic {}",
            base64(format!("{}:{password}", live.user).as_bytes())
        )
    });
    let post = |path: &str, body: serde_json::Value| -> Result<Option<serde_json::Value>, String> {
        let url = format!("{base}/db/{}/{path}", live.database);
        let mut request = ureq::post(&url)
            .set("Content-Type", "application/json")
            .set("Accept", "application/json");
        if let Some(login) = &login {
            request = request.set("Authorization", login);
        }
        match request.send_string(&body.to_string()) {
            Ok(response) => {
                let text = response.into_string().map_err(|e| e.to_string())?;
                serde_json::from_str(&text)
                    .map(Some)
                    .map_err(|e| format!("{url} did not answer in JSON: {e}"))
            }
            Err(ureq::Error::Status(404, _)) => Ok(None),
            Err(ureq::Error::Status(401, _)) => Err(format!(
                "{url} refused the login; set {} to the password of `{}`",
                live.password_env, live.user
            )),
            Err(ureq::Error::Status(code, response)) => Err(format!(
                "{url} answered {code}: {}",
                response.into_string().unwrap_or_default()
            )),
            Err(e) => Err(format!("cannot reach {url}: {e}")),
        }
    };
    let rows = |v: &serde_json::Value| -> Vec<Vec<serde_json::Value>> {
        v.as_array()
            .map(|rows| rows.iter().filter_map(|r| r.as_array().cloned()).collect())
            .unwrap_or_default()
    };

    // The transactional endpoint of Neo4j 4 and 5.
    if let Some(answer) = post(
        "tx/commit",
        serde_json::json!({"statements": [{"statement": query}]}),
    )? {
        if let Some(error) = answer["errors"].as_array().and_then(|e| e.first()) {
            return Err(format!(
                "the database rejected a query: {}",
                error["message"]
            ));
        }
        let data = answer["results"][0]["data"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        return Ok(data
            .iter()
            .flat_map(|d| rows(&serde_json::json!([d["row"]])))
            .collect());
    }
    // The Query API that replaces it.
    match post("query/v2", serde_json::json!({"statement": query}))? {
        Some(answer) => Ok(rows(&answer["data"]["values"])),
        None => Err(format!(
            "{base} has neither /db/{0}/tx/commit nor /db/{0}/query/v2; is this Neo4j's HTTP port, and does the database `{0}` exist?",
            live.database
        )),
    }
}

#[cfg(feature = "live")]
fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}
