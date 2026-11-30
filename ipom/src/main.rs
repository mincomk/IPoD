use ipom::{FileWindow, Ipom, IpomConfig};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 4 {
        eprintln!(
            "usage: {} <tap-name> <local-window-file> <peer-window-file> [window-chars]",
            args[0]
        );
        return ExitCode::FAILURE;
    }

    let mut config = IpomConfig::default();
    if let Some(n) = args.get(4) {
        match n.parse() {
            Ok(n) if n >= 3 => config.window_size_chars = n,
            _ => {
                eprintln!("window-chars must be an integer >= 3");
                return ExitCode::FAILURE;
            }
        }
    }

    let ipom = match Ipom::open(
        &args[1],
        config,
        FileWindow::new(&args[2]),
        FileWindow::new(&args[3]),
    ) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("failed to open tap {}: {e}", args[1]);
            return ExitCode::FAILURE;
        }
    };
    eprintln!("ipom: tap {} up", ipom.tap_name());

    match ipom.run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ipom: {e}");
            ExitCode::FAILURE
        }
    }
}
