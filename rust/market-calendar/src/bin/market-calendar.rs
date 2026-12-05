//! Command-line surface used for deployment smoke checks and the independent
//! Python cross-check.  The product library itself has no I/O.

use std::io::Read;
use std::process::ExitCode;

use chart_market_calendar::{
    calendar_table_sha256, canonical_table, embedded_sha256, execute_queries, session_count,
    supported_range, table_sha256, CalendarError,
};
use serde_json::Value;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let result = match arguments.as_slice() {
        [command] if command == "table" => print_table(),
        [command] if command == "hash" => print_hashes(),
        [command] if command == "verify" => verify_data(),
        [command, path] if command == "query" => run_query_file(path),
        _ => {
            eprintln!("usage: market-calendar <table|hash|verify|query <queries.json>>");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn print_table() -> Result<(), CalendarError> {
    print!("{}", canonical_table()?);
    Ok(())
}

fn print_hashes() -> Result<(), CalendarError> {
    println!("XNYS\t{}", calendar_table_sha256("XNYS")?);
    println!("XKRX\t{}", calendar_table_sha256("XKRX")?);
    println!("all\t{}", table_sha256()?);
    println!("data\t{}", embedded_sha256());
    Ok(())
}

fn verify_data() -> Result<(), CalendarError> {
    let manifest: Value = serde_json::from_str(include_str!("../../data/manifest.json"))
        .map_err(|_| CalendarError::DataCorrupt("manifest-json"))?;
    let expected = manifest["data_file"]["sha256"]
        .as_str()
        .ok_or(CalendarError::DataCorrupt("manifest-hash"))?;
    if embedded_sha256() != expected {
        return Err(CalendarError::DataCorrupt("data-hash-mismatch"));
    }
    let expected_table = manifest["table"]["sha256"]
        .as_str()
        .ok_or(CalendarError::DataCorrupt("manifest-table-hash"))?;
    if table_sha256()? != expected_table {
        return Err(CalendarError::DataCorrupt("table-hash-mismatch"));
    }
    println!("ok\tsessions.bin\t{}", embedded_sha256());
    println!("ok\ttable\t{}", table_sha256()?);
    for code in ["XNYS", "XKRX"] {
        let (first, last) = supported_range(code)?;
        println!("ok\t{code}\t{first}\t{last}\t{}", session_count(code)?);
    }
    Ok(())
}

fn run_query_file(path: &str) -> Result<(), CalendarError> {
    let mut input = String::new();
    std::fs::File::open(path)
        .and_then(|mut file| file.read_to_string(&mut input))
        .map_err(|_| CalendarError::InvalidQuery)?;
    let queries: Value = serde_json::from_str(&input).map_err(|_| CalendarError::InvalidQuery)?;
    let queries = queries.as_array().ok_or(CalendarError::InvalidQuery)?;
    let answers = execute_queries(queries);
    let output = serde_json::to_string_pretty(&answers)
        .map_err(|_| CalendarError::DataCorrupt("json-output"))?;
    println!("{output}");
    Ok(())
}
