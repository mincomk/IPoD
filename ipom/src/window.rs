use std::fs;
use std::io::{self, ErrorKind};
use std::path::PathBuf;

pub trait LocalWindow {
    fn write(&mut self, content: &str) -> io::Result<()>;
}

pub trait PeerWindow {
    fn read(&mut self) -> io::Result<String>;
}

pub struct FileWindow {
    path: PathBuf,
}

impl FileWindow {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        FileWindow { path: path.into() }
    }
}

impl LocalWindow for FileWindow {
    fn write(&mut self, content: &str) -> io::Result<()> {
        let mut tmp = self.path.clone().into_os_string();
        tmp.push(".tmp");
        fs::write(&tmp, content)?;
        fs::rename(&tmp, &self.path)
    }
}

impl PeerWindow for FileWindow {
    fn read(&mut self) -> io::Result<String> {
        match fs::read_to_string(&self.path) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
            r => r,
        }
    }
}
