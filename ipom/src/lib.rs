mod link;
mod window;

pub use link::*;
pub use window::*;

use std::io;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::Duration;

pub use tun_tap::{Iface, Mode};

#[derive(Debug, Clone, Copy)]
pub struct IpomConfig {
    pub window_size_chars: usize,
    pub poll_interval: Duration,
    pub queue_frames: usize,
    pub frame_buf: usize,
}

impl Default for IpomConfig {
    fn default() -> Self {
        IpomConfig {
            window_size_chars: 1024,
            poll_interval: Duration::from_millis(10),
            queue_frames: 64,
            frame_buf: 65536,
        }
    }
}

pub struct Ipom<L, P> {
    config: IpomConfig,
    tap: Arc<Iface>,
    local: L,
    peer: P,
}

impl<L: LocalWindow, P: PeerWindow> Ipom<L, P> {
    pub fn open(ifname: &str, config: IpomConfig, local: L, peer: P) -> io::Result<Self> {
        let tap = Iface::without_packet_info(ifname, Mode::Tap)?;
        Ok(Self::with_iface(tap, config, local, peer))
    }

    pub fn with_iface(tap: Iface, config: IpomConfig, local: L, peer: P) -> Self {
        Ipom {
            config,
            tap: Arc::new(tap),
            local,
            peer,
        }
    }

    pub fn tap_name(&self) -> &str {
        self.tap.name()
    }

    pub fn run(mut self) -> io::Result<()> {
        let outgoing = spawn_tap_reader(
            Arc::clone(&self.tap),
            self.config.queue_frames,
            self.config.frame_buf,
        );
        let mut link = Link::new(self.config.window_size_chars);
        let mut written = link.window();
        self.local.write(&written)?;
        let mut last_peer = None;

        loop {
            if link.is_idle() {
                match outgoing.try_recv() {
                    Ok(frame) => {
                        let _ = link.push(frame);
                    }
                    Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => {
                        return Err(io::Error::other("tap reader stopped"));
                    }
                }
            }

            let peer = self.peer.read()?;
            if let Some(frame) = link.step(&peer) {
                self.tap.send(&frame)?;
            }

            let window = link.window();
            let changed = window != written || last_peer.as_ref() != Some(&peer);
            if window != written {
                self.local.write(&window)?;
                written = window;
            }
            last_peer = Some(peer);

            if !changed {
                thread::sleep(self.config.poll_interval);
            }
        }
    }
}

fn spawn_tap_reader(tap: Arc<Iface>, queue: usize, buf_len: usize) -> Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::sync_channel(queue);
    thread::spawn(move || {
        let mut buf = vec![0u8; buf_len];
        loop {
            let n = match tap.recv(&mut buf) {
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return,
            };
            match tx.try_send(buf[..n].to_vec()) {
                Ok(()) | Err(mpsc::TrySendError::Full(_)) => {}
                Err(mpsc::TrySendError::Disconnected(_)) => return,
            }
        }
    });
    rx
}
