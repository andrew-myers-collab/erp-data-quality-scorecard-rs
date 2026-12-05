//! Entry point of the `dq-scorecard` command.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(dq_scorecard::cli::run(&args));
}
