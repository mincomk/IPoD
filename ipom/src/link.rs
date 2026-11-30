use mow::{MoWConfig, MoWRecv, MoWSend, RecvEvent, SendState};

pub const IDLE_ACK: char = '-';

pub struct Link {
    inner: MoWConfig,
    frame: Option<Vec<u8>>,
    cursor: usize,
    ticker: bool,
    state: SendState,
    seq: String,
    ack: String,
    rx: MoWRecv,
}

impl Link {
    pub fn new(window_size_chars: usize) -> Self {
        assert!(window_size_chars >= 4);
        let inner = MoWConfig {
            window_size_chars: window_size_chars - 1,
        };
        Link {
            inner,
            frame: None,
            cursor: 0,
            ticker: false,
            state: SendState::Ready,
            seq: String::new(),
            ack: IDLE_ACK.to_string(),
            rx: MoWRecv::new(inner),
        }
    }

    pub fn window_size_chars(&self) -> usize {
        self.inner.window_size_chars + 1
    }

    pub fn is_idle(&self) -> bool {
        self.frame.is_none()
    }

    pub fn push(&mut self, frame: Vec<u8>) -> Result<(), Vec<u8>> {
        if !self.is_idle() {
            return Err(frame);
        }
        self.frame = Some(frame);
        self.cursor = 0;
        self.state = SendState::Ready;
        self.emit();
        Ok(())
    }

    pub fn window(&self) -> String {
        format!("{}{}", self.ack, self.seq)
    }

    pub fn step(&mut self, peer_window: &str) -> Option<Vec<u8>> {
        let mut chars = peer_window.chars();
        let ack_slot = chars.next().map(String::from).unwrap_or_default();
        let data_slot = chars.as_str();

        self.observe(&ack_slot);
        self.receive(data_slot)
    }

    fn sender<R>(&mut self, f: impl FnOnce(&mut MoWSend) -> R) -> Option<R> {
        let data = self.frame.as_deref()?;
        let mut tx = MoWSend {
            config: self.inner,
            data,
            cursor: self.cursor,
            ticker: self.ticker,
            state: self.state,
        };
        let r = f(&mut tx);
        self.cursor = tx.cursor;
        self.ticker = tx.ticker;
        self.state = tx.state;
        Some(r)
    }

    fn observe(&mut self, ack_slot: &str) {
        if self.sender(|tx| tx.observe(ack_slot)).is_none() {
            return;
        }
        if self.state == SendState::Done {
            self.frame = None;
            self.cursor = 0;
            self.state = SendState::Ready;
        } else {
            self.emit();
        }
    }

    fn emit(&mut self) {
        if let Some(Some(seq)) = self.sender(|tx| tx.next_seq()) {
            self.seq = seq;
        }
    }

    fn receive(&mut self, data_slot: &str) -> Option<Vec<u8>> {
        match self.rx.poll(data_slot) {
            RecvEvent::Ignored => None,
            RecvEvent::Ack(ack) => {
                self.ack = ack;
                None
            }
            RecvEvent::Complete { ack, data } => {
                self.ack = ack;
                let last_ticker = self.rx.last_ticker;
                self.rx = MoWRecv::new(self.inner);
                self.rx.last_ticker = last_ticker;
                Some(data)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    struct Side {
        link: Link,
        queue: VecDeque<Vec<u8>>,
        got: Vec<Vec<u8>>,
        history: Vec<String>,
    }

    impl Side {
        fn new(window: usize, frames: &[Vec<u8>]) -> Self {
            let link = Link::new(window);
            let history = vec![link.window()];
            Side {
                link,
                queue: frames.iter().cloned().collect(),
                got: Vec::new(),
                history,
            }
        }

        fn tick(&mut self, peer: &str) {
            if let Some(f) = self.link.step(peer) {
                self.got.push(f);
            }
            if self.link.is_idle()
                && let Some(f) = self.queue.pop_front()
            {
                self.link.push(f).unwrap();
            }
            let w = self.link.window();
            assert!(w.chars().count() <= self.link.window_size_chars());
            self.history.push(w);
        }

        fn done(&self, expected: usize) -> bool {
            self.queue.is_empty() && self.link.is_idle() && self.got.len() == expected
        }
    }

    fn frames(n: usize, seed: usize) -> Vec<Vec<u8>> {
        (0..n)
            .map(|i| {
                let len = (i * 37 + seed * 11) % 120 + 1;
                (0..len).map(|j| (j * 13 + i * 7 + seed) as u8).collect()
            })
            .collect()
    }

    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0 >> 33
        }
    }

    fn run(window: usize, lag: usize, seed: u64) {
        let fa = frames(25, 1);
        let fb = frames(30, 2);
        let mut a = Side::new(window, &fa);
        let mut b = Side::new(window, &fb);
        let mut rng = Lcg(seed);

        let mut a_view = 0;
        let mut b_view = 0;

        for _ in 0..200_000 {
            if a.done(fb.len()) && b.done(fa.len()) {
                break;
            }
            let advance = |view: &mut usize, h: &Vec<String>, r: u64| {
                let newest = h.len() - 1;
                let floor = newest.saturating_sub(lag).max(*view);
                *view = floor + (r as usize) % (newest - floor + 1);
                h[*view].clone()
            };
            if rng.next().is_multiple_of(2) {
                let peer = advance(&mut a_view, &b.history, rng.next());
                a.tick(&peer);
            } else {
                let peer = advance(&mut b_view, &a.history, rng.next());
                b.tick(&peer);
            }
        }

        assert_eq!(b.got, fa, "window={window} lag={lag}");
        assert_eq!(a.got, fb, "window={window} lag={lag}");
    }

    #[test]
    fn bidirectional_in_order() {
        for window in [4, 5, 9, 64] {
            run(window, 0, 7);
        }
    }

    #[test]
    fn bidirectional_with_stale_reads() {
        for window in [4, 5, 16, 200] {
            for lag in [1, 3, 8] {
                run(window, lag, window as u64 * 31 + lag as u64);
            }
        }
    }

    #[test]
    fn empty_peer_window_is_ignored() {
        let mut l = Link::new(4);
        l.push(b"abc".to_vec()).unwrap();
        let before = l.window();
        assert_eq!(l.step(""), None);
        assert_eq!(l.window(), before);
        assert!(!l.is_idle());
    }

    #[test]
    fn push_rejected_while_busy() {
        let mut l = Link::new(4);
        l.push(vec![1]).unwrap();
        assert_eq!(l.push(vec![2]), Err(vec![2]));
    }
}
