mod marker;
use base64::Engine as _;
use std::str::FromStr;

pub use marker::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MoWConfig {
    pub window_size_chars: usize,
}

fn split_marker(seq: &str) -> Option<(Marker, &str)> {
    let head = seq.get(0..1)?;
    let marker = Marker::from_str(head).ok()?;
    Some((marker, &seq[1..]))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendState {
    Ready,
    AwaitingAck { ticker: bool, last: bool },
    Done,
}

pub struct MoWSend<'a> {
    pub config: MoWConfig,
    pub data: &'a [u8],
    pub cursor: usize,
    pub ticker: bool,
    pub state: SendState,
}

impl<'a> MoWSend<'a> {
    pub fn new(config: MoWConfig, data: &'a [u8]) -> Self {
        assert!(config.window_size_chars >= 3);
        MoWSend {
            config,
            data,
            cursor: 0,
            ticker: false,
            state: SendState::Ready,
        }
    }

    pub fn next_seq(&mut self) -> Option<String> {
        if self.state != SendState::Ready {
            return None;
        }

        let packet_size = (self.config.window_size_chars - 1) * 3 / 4;
        let end = std::cmp::min(self.cursor + packet_size, self.data.len());
        let packet = &self.data[self.cursor..end];
        self.cursor = end;

        let last = self.cursor >= self.data.len();

        let marker = Marker::Data {
            ticker: self.ticker,
            fin: last,
        }
        .to_string();

        self.state = SendState::AwaitingAck {
            ticker: self.ticker,
            last,
        };

        Some(format!(
            "{}{}",
            marker,
            base64::engine::general_purpose::STANDARD_NO_PAD.encode(packet)
        ))
    }

    pub fn observe(&mut self, peer_window: &str) {
        let SendState::AwaitingAck { ticker, last } = self.state else {
            return;
        };
        let Some((marker, _)) = split_marker(peer_window) else {
            return;
        };
        if marker == (Marker::Ack { ticker }) {
            self.ticker = !self.ticker;
            self.state = if last {
                SendState::Done
            } else {
                SendState::Ready
            };
        }
    }

    pub fn is_done(&self) -> bool {
        self.state == SendState::Done
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecvEvent {
    Ignored,
    Ack(String),
    Complete { ack: String, data: Vec<u8> },
}

pub struct MoWRecv {
    pub config: MoWConfig,
    pub received_data: Option<Vec<u8>>,
    pub last_ticker: bool,
}

impl MoWRecv {
    pub fn new(config: MoWConfig) -> MoWRecv {
        MoWRecv {
            config,
            received_data: Some(Vec::new()),
            last_ticker: true,
        }
    }

    pub fn poll(&mut self, peer_window: &str) -> RecvEvent {
        let Some((Marker::Data { ticker, fin }, payload)) = split_marker(peer_window) else {
            return RecvEvent::Ignored;
        };

        let ack = Marker::Ack { ticker }.to_string();

        if ticker == self.last_ticker {
            return RecvEvent::Ack(ack);
        }

        let Some(buf) = self.received_data.as_mut() else {
            return RecvEvent::Ignored;
        };
        let Ok(packet_data) = base64::engine::general_purpose::STANDARD_NO_PAD.decode(payload)
        else {
            return RecvEvent::Ignored;
        };
        buf.extend_from_slice(&packet_data);
        self.last_ticker = ticker;

        if fin {
            let data = self.received_data.take().unwrap_or_default();
            RecvEvent::Complete { ack, data }
        } else {
            RecvEvent::Ack(ack)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transfer(window: usize, data: &[u8]) -> Vec<u8> {
        let config = MoWConfig {
            window_size_chars: window,
        };
        let mut tx = MoWSend::new(config, data);
        let mut rx = MoWRecv::new(config);
        let mut tx_window = String::new();
        let mut rx_window = String::new();
        let mut received = None;

        for _ in 0..100_000 {
            if tx.is_done() {
                break;
            }
            if let Some(s) = tx.next_seq() {
                assert!(s.chars().count() <= window);
                tx_window = s;
            }
            match rx.poll(&tx_window) {
                RecvEvent::Ignored => {}
                RecvEvent::Ack(a) => rx_window = a,
                RecvEvent::Complete { ack, data } => {
                    rx_window = ack;
                    received = Some(data);
                }
            }
            tx.observe(&rx_window);
        }

        assert!(tx.is_done());
        received.expect("transfer did not complete")
    }

    #[test]
    fn roundtrip_various_sizes() {
        for window in [3, 4, 8, 33] {
            for len in [0, 1, 2, 3, 15, 16, 17, 1000] {
                let data: Vec<u8> = (0..len).map(|i| (i * 7 + 3) as u8).collect();
                assert_eq!(transfer(window, &data), data, "window={window} len={len}");
            }
        }
    }

    #[test]
    fn sender_waits_for_ack() {
        let config = MoWConfig {
            window_size_chars: 3,
        };
        let mut tx = MoWSend::new(config, b"abcdef");
        let first = tx.next_seq().unwrap();
        assert!(tx.next_seq().is_none());
        tx.observe(&first);
        assert!(tx.next_seq().is_none());
    }

    #[test]
    fn receiver_reacks_duplicates() {
        let config = MoWConfig {
            window_size_chars: 4,
        };
        let mut tx = MoWSend::new(config, b"hello world");
        let mut rx = MoWRecv::new(config);
        let s = tx.next_seq().unwrap();
        let RecvEvent::Ack(a1) = rx.poll(&s) else {
            panic!()
        };
        let RecvEvent::Ack(a2) = rx.poll(&s) else {
            panic!()
        };
        assert_eq!(a1, a2);
        assert_eq!(rx.received_data.as_ref().unwrap(), b"he");
    }

    #[test]
    fn windows_ignore_wrong_kind() {
        let config = MoWConfig {
            window_size_chars: 4,
        };
        let mut tx = MoWSend::new(config, b"hi");
        let mut rx = MoWRecv::new(config);
        let data = tx.next_seq().unwrap();
        let ack = Marker::Ack { ticker: false }.to_string();
        assert_eq!(rx.poll(&ack), RecvEvent::Ignored);
        tx.observe(&data);
        assert!(!tx.is_done());
        tx.observe(&ack);
        assert!(tx.is_done());
    }
}
