use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    Data { ticker: bool, fin: bool },
    Ack { ticker: bool },
}

impl fmt::Display for Marker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let marker = match *self {
            Marker::Data {
                ticker: true,
                fin: false,
            } => "A",
            Marker::Data {
                ticker: true,
                fin: true,
            } => "B",
            Marker::Ack { ticker: true } => "C",
            Marker::Data {
                ticker: false,
                fin: false,
            } => "D",
            Marker::Data {
                ticker: false,
                fin: true,
            } => "E",
            Marker::Ack { ticker: false } => "F",
        };
        f.write_str(marker)
    }
}

impl FromStr for Marker {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "A" => Ok(Marker::Data {
                ticker: true,
                fin: false,
            }),
            "B" => Ok(Marker::Data {
                ticker: true,
                fin: true,
            }),
            "C" => Ok(Marker::Ack { ticker: true }),
            "D" => Ok(Marker::Data {
                ticker: false,
                fin: false,
            }),
            "E" => Ok(Marker::Data {
                ticker: false,
                fin: true,
            }),
            "F" => Ok(Marker::Ack { ticker: false }),
            _ => Err(()),
        }
    }
}
