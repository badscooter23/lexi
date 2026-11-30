//! The `lexi` binary: wires the process's argv and stdio to [`lexi_cli::run`].

use std::process::ExitCode;

/// The stack the CLI runs on. Windows gives a program's main thread only
/// 1 MB, which a debug build's command parsing can outgrow; so the CLI runs
/// on a thread of its own with more.
const STACK_SIZE: usize = 16 * 1024 * 1024;

fn main() -> ExitCode {
    let cli = std::thread::Builder::new()
        .name("lexi".into())
        .stack_size(STACK_SIZE)
        .spawn(|| {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("couldn't start the async runtime");
            rt.block_on(run())
        })
        .expect("couldn't start the CLI's thread");
    // A panic has already printed its message; exit as Rust does after one.
    ExitCode::from(cli.join().unwrap_or(101))
}

async fn run() -> u8 {
    use std::io::IsTerminal;
    let mut out = std::io::stdout();
    let mut err = std::io::stderr();
    let color = err.is_terminal() && std::env::var_os("NO_COLOR").is_none();
    let opts = lexi_cli::RunOptions {
        color,
        allow_shell: true,
    };
    lexi_cli::run_with(std::env::args_os(), &mut out, &mut err, opts).await
}
