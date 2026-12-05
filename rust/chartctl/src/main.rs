use std::io::Write;
fn main() {
    let output = chartctl::run(&std::env::args().skip(1).collect::<Vec<_>>());
    let stdout = std::io::stdout().write_all(output.stdout.as_bytes());
    let stderr = std::io::stderr().write_all(output.stderr.as_bytes());
    std::process::exit(if stdout.is_err() || stderr.is_err() {
        1
    } else {
        output.code
    });
}
