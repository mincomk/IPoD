mod window;

use ipom::{Ipom, IpomConfig};
use std::io;
use std::time::Duration;

pub const DEFAULT_WINDOW_CHARS: usize = 96;
pub const MAX_WINDOW_CHARS: usize = 96;

#[derive(Debug, Clone)]
pub struct IpodConfig {
    pub tap_name: String,
    pub channel_id: String,
    pub local_message_id: String,
    pub peer_message_id: String,
    pub token: String,
    pub window_size_chars: usize,
    pub poll_interval: Duration,
    pub read_interval: Duration,
}

impl IpodConfig {
    pub fn new(
        tap_name: impl Into<String>,
        channel_id: impl Into<String>,
        local_message_id: impl Into<String>,
        peer_message_id: impl Into<String>,
        token: impl Into<String>,
    ) -> Self {
        IpodConfig {
            tap_name: tap_name.into(),
            channel_id: channel_id.into(),
            local_message_id: local_message_id.into(),
            peer_message_id: peer_message_id.into(),
            token: token.into(),
            window_size_chars: DEFAULT_WINDOW_CHARS,
            poll_interval: Duration::from_millis(100),
            read_interval: Duration::from_secs(1),
        }
    }
}

pub fn run(config: IpodConfig) -> io::Result<()> {
    if !(4..=MAX_WINDOW_CHARS).contains(&config.window_size_chars) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "window-chars must be between 4 and {MAX_WINDOW_CHARS}, got {}",
                config.window_size_chars
            ),
        ));
    }

    let (local, peer) = window::windows(
        config.token,
        config.channel_id.clone(),
        config.local_message_id.clone(),
        config.peer_message_id.clone(),
        config.read_interval,
    )?;

    let ipom_config = IpomConfig {
        window_size_chars: config.window_size_chars,
        poll_interval: config.poll_interval,
        ..IpomConfig::default()
    };

    let ipom = Ipom::open(&config.tap_name, ipom_config, local, peer)?;
    eprintln!(
        "ipod: tap {} <-> discord message {}/{} ({} window chars)",
        ipom.tap_name(),
        config.channel_id,
        config.peer_message_id,
        config.window_size_chars
    );
    ipom.run()
}
