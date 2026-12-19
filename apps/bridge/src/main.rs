use std::io::IsTerminal;

fn main() {
    let stdin = std::io::stdin();
    let stdin_is_terminal = stdin.is_terminal();
    let mut stdin = stdin.lock();
    let mut stdout = std::io::stdout().lock();
    let mut stderr = std::io::stderr().lock();
    let code = rag_bridge::cli::run(
        std::env::args_os(),
        None,
        &mut rag_bridge::cli::Io {
            stdin: &mut stdin,
            stdin_is_terminal,
            stdout: &mut stdout,
            stderr: &mut stderr,
        },
    );
    drop((stdout, stderr));
    std::process::exit(code);
}
