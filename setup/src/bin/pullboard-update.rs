//! Token-free host deployment maintenance; never starts the application or writes upstream.
#![forbid(unsafe_code)]

use pullboard_setup::deployment;
use tokio_util::sync::CancellationToken;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    if arguments == ["--help"] {
        println!(
            "pullboard-update: prepare the matching image and managed Quadlet before startup.\nVerifies signatures when cosign is available; otherwise trusts registry HTTPS and digest matching.\nRuns as a systemd user oneshot; never starts/restarts PullBoard or reads application YAML."
        );
        return;
    }
    if arguments == ["--version"] {
        println!("pullboard-update {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if !arguments.is_empty() {
        eprintln!("Unsupported updater arguments. Use --help.");
        std::process::exit(2);
    }
    let cancel = CancellationToken::new();
    let signal = cancel.clone();
    tokio::spawn(async move {
        let mut term =
            match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                Ok(term) => term,
                Err(_) => return,
            };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {},
            _ = term.recv() => {},
        }
        signal.cancel();
    });
    let result = deployment::update(&cancel).await;
    match result {
        Ok(message) => println!("{message}"),
        Err(error) => {
            eprintln!("PullBoard deployment: {error}");
            std::process::exit(1);
        }
    }
}
