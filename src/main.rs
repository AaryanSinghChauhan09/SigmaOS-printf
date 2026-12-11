#![forbid(unsafe_code)]
use sigmaos_printf::format;
use std::env;
use std::io::{self, Write};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "--version") {
        println!("Usage: printf FORMAT [ARGUMENT]...\n\nFormat and print ARGUMENT(s) under control of FORMAT.\n\n  --help        display this help and exit\n  --version     output version information and exit");
        return ExitCode::SUCCESS;
    }
    if args.is_empty() {
        eprintln!("printf: missing operand");
        eprintln!("Try 'printf --help' for more information.");
        return ExitCode::from(1);
    }
    let fmt = &args[0];
    let rest = &args[1..];
    let out = format(fmt, rest);
    let _ = io::stdout().write_all(out.as_bytes());
    ExitCode::SUCCESS
}
