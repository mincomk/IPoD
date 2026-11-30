use ipod::{DEFAULT_WINDOW_CHARS, IpodConfig, MAX_WINDOW_CHARS, run};
use std::env;
use std::process::ExitCode;

fn usage(program: &str) {
    eprintln!(
        "usage: {program} <tap-name> <peer-user-id> [window-chars]\n\
         \n\
         Tunnel IP over Discord profile bios. Your bio is the local window and\n\
         <peer-user-id>'s bio is the peer window.\n\
         \n\
         Set DISCORD_TOKEN to an account token. Prefix bot tokens with \"Bot \".\n\
         window-chars must be 3..={MAX_WINDOW_CHARS} (default {DEFAULT_WINDOW_CHARS})."
    );
}

fn main() -> ExitCode {
    dotenvy::dotenv().ok();

    let mut args = env::args();
    let program = args.next().unwrap_or_else(|| "ipod".into());
    let mut args = args.peekable();

    if matches!(args.peek().map(String::as_str), Some("-h" | "--help")) {
        usage(&program);
        return ExitCode::SUCCESS;
    }

    let Some(tap_name) = args.next() else {
        usage(&program);
        return ExitCode::FAILURE;
    };
    let Some(peer_user_id) = args.next() else {
        usage(&program);
        return ExitCode::FAILURE;
    };
    let window_size_chars = match args.next() {
        Some(raw) => match raw.parse() {
            Ok(n) => n,
            Err(_) => {
                eprintln!("window-chars must be an integer");
                return ExitCode::FAILURE;
            }
        },
        None => DEFAULT_WINDOW_CHARS,
    };
    if args.next().is_some() {
        usage(&program);
        return ExitCode::FAILURE;
    }
    if !(4..=MAX_WINDOW_CHARS).contains(&window_size_chars) {
        eprintln!("window-chars must be between 4 and {MAX_WINDOW_CHARS}");
        return ExitCode::FAILURE;
    }

    let token = match env::var("DISCORD_TOKEN") {
        Ok(token) if !token.trim().is_empty() => token,
        _ => {
            eprintln!("DISCORD_TOKEN must be set");
            return ExitCode::FAILURE;
        }
    };

    let mut config = IpodConfig::new(tap_name, peer_user_id, token);
    config.window_size_chars = window_size_chars;

    match run(config) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ipod: {error}");
            ExitCode::FAILURE
        }
    }
}
