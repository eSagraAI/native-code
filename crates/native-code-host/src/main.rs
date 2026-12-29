fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match native_code_host::cli::run(&args) {
        Some(Ok(())) => 0,
        Some(Err(error)) => {
            eprintln!("{error}");
            1
        }
        None => native_code_core::bridge_cli::run(&args).unwrap_or_else(|| {
            eprintln!("Unknown command. See native-code-host --help");
            2
        }),
    };
    std::process::exit(code);
}
