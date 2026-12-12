//! RFC 2217 ("Telnet Com Port Control"): a serial port shared over TCP. The simulator is the
//! server, so an application can open the device as `rfc2217://host:port` (pyserial, and other
//! serial libraries) without a virtual COM port driver.
//!
//! This module is only the protocol: it splits what the client sends into serial data and Telnet
//! commands, answers the commands, and escapes outgoing data. The socket handling lives in
//! `transport`.

use periphsim_core::profile::{Flow, Parity};

const IAC: u8 = 255;
const DONT: u8 = 254;
const DO: u8 = 253;
const WONT: u8 = 252;
const WILL: u8 = 251;
const SB: u8 = 250;
const SE: u8 = 240;

const BINARY: u8 = 0;
#[cfg(test)]
const ECHO: u8 = 1;
const SGA: u8 = 3;
const COM_PORT: u8 = 44;

// Client -> server commands inside `IAC SB COM_PORT <cmd> ... IAC SE`; the server answers `cmd + 100`.
const SIGNATURE: u8 = 0;
const SET_BAUDRATE: u8 = 1;
const SET_DATASIZE: u8 = 2;
const SET_PARITY: u8 = 3;
const SET_STOPSIZE: u8 = 4;
const SET_CONTROL: u8 = 5;
const NOTIFY_LINESTATE: u8 = 6;
const NOTIFY_MODEMSTATE: u8 = 7;
const FLOWCONTROL_SUSPEND: u8 = 8;
const FLOWCONTROL_RESUME: u8 = 9;
const SET_LINESTATE_MASK: u8 = 10;
const SET_MODEMSTATE_MASK: u8 = 11;
const PURGE_DATA: u8 = 12;
const SERVER_OFFSET: u8 = 100;

/// Modem lines the simulated device reports: carrier detect, data set ready, clear to send.
const MODEM_STATE: u8 = 0x80 | 0x20 | 0x10;
/// Line state: transmitter empty, nothing pending.
const LINE_STATE: u8 = 0x40 | 0x20;

/// Line settings as RFC 2217 numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Line {
    pub baud: u32,
    pub data_bits: u8,
    /// 1 none, 2 odd, 3 even, 4 mark, 5 space.
    pub parity: u8,
    /// 1 = 1, 2 = 2, 3 = 1.5 stop bits.
    pub stop: u8,
}

impl Line {
    pub fn new(baud: u32, data_bits: u8, parity: Parity, stop_bits: u8) -> Line {
        let parity = match parity {
            Parity::None => 1,
            Parity::Odd => 2,
            Parity::Even => 3,
        };
        Line { baud, data_bits, parity, stop: if stop_bits == 2 { 2 } else { 1 } }
    }

    pub fn describe(&self) -> String {
        let p = match self.parity {
            1 => "N",
            2 => "O",
            3 => "E",
            4 => "M",
            5 => "S",
            _ => "?",
        };
        let s = match self.stop {
            2 => "2",
            3 => "1.5",
            _ => "1",
        };
        format!("{} {}{}{}", self.baud, self.data_bits, p, s)
    }
}

enum State {
    Data,
    Iac,
    Option(u8),
    Sub,
    SubIac,
}

/// One client connection.
pub(crate) struct Session {
    state: State,
    sub: Vec<u8>,
    /// Options we already said WILL / DO (or refused) for, so negotiation never loops.
    will_sent: [bool; 256],
    do_sent: [bool; 256],
    /// What the device is configured for.
    device: Line,
    /// What the client last asked for.
    pub client: Line,
    flow: u8,
    com_port_agreed: bool,
    dtr: bool,
    rts: bool,
}

/// What one chunk from the client turned into.
#[derive(Default, Debug)]
pub(crate) struct Fed {
    /// Serial data for the device.
    pub data: Vec<u8>,
    /// Bytes to send back to the client (negotiation and command answers).
    pub reply: Vec<u8>,
    /// Things worth showing in the monitor, e.g. "client set 19200 8N1".
    pub notes: Vec<String>,
}

impl Session {
    pub fn new(device: Line, flow: Flow) -> Session {
        Session {
            state: State::Data,
            sub: Vec::new(),
            will_sent: [false; 256],
            do_sent: [false; 256],
            device,
            client: device,
            flow: match flow {
                Flow::None => 1,
                Flow::Software => 2,
                Flow::Hardware => 3,
            },
            com_port_agreed: false,
            dtr: true,
            rts: true,
        }
    }

    /// What the server sends right after the client connects.
    pub fn greeting(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        for opt in [BINARY, SGA] {
            self.will(opt, &mut out);
        }
        for opt in [BINARY, SGA, COM_PORT] {
            self.do_(opt, &mut out);
        }
        out
    }

    fn will(&mut self, opt: u8, out: &mut Vec<u8>) {
        if !self.will_sent[opt as usize] {
            self.will_sent[opt as usize] = true;
            out.extend_from_slice(&[IAC, WILL, opt]);
        }
    }

    fn do_(&mut self, opt: u8, out: &mut Vec<u8>) {
        if !self.do_sent[opt as usize] {
            self.do_sent[opt as usize] = true;
            out.extend_from_slice(&[IAC, DO, opt]);
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Fed {
        let mut fed = Fed::default();
        for &b in bytes {
            self.state = match std::mem::replace(&mut self.state, State::Data) {
                State::Data if b == IAC => State::Iac,
                State::Data => {
                    fed.data.push(b);
                    State::Data
                }
                State::Iac => match b {
                    IAC => {
                        fed.data.push(IAC);
                        State::Data
                    }
                    WILL | WONT | DO | DONT => State::Option(b),
                    SB => {
                        self.sub.clear();
                        State::Sub
                    }
                    // NOP, break, go-ahead and the like: nothing to do.
                    _ => State::Data,
                },
                State::Option(verb) => {
                    self.negotiate(verb, b, &mut fed.reply);
                    State::Data
                }
                State::Sub if b == IAC => State::SubIac,
                State::Sub => {
                    self.sub.push(b);
                    State::Sub
                }
                State::SubIac => match b {
                    SE => {
                        let sub = std::mem::take(&mut self.sub);
                        self.subnegotiation(&sub, &mut fed);
                        State::Data
                    }
                    IAC => {
                        self.sub.push(IAC);
                        State::Sub
                    }
                    // Malformed; drop what we have.
                    _ => State::Data,
                },
            };
        }
        fed
    }

    fn negotiate(&mut self, verb: u8, opt: u8, out: &mut Vec<u8>) {
        match verb {
            DO => match opt {
                BINARY | SGA => self.will(opt, out),
                _ if !self.will_sent[opt as usize] => {
                    // ECHO, COM_PORT from the client side and anything else: politely refuse once.
                    self.will_sent[opt as usize] = true;
                    out.extend_from_slice(&[IAC, WONT, opt]);
                }
                _ => {}
            },
            WILL => match opt {
                COM_PORT => {
                    let first = !self.com_port_agreed;
                    self.com_port_agreed = true;
                    self.do_(opt, out);
                    // Clients cache the modem lines (CTS, DSR, CD) from the server's notifications
                    // and do not ask for them: report them once the option is agreed.
                    if first {
                        modem_state(out);
                    }
                }
                BINARY | SGA => self.do_(opt, out),
                _ if !self.do_sent[opt as usize] => {
                    self.do_sent[opt as usize] = true;
                    out.extend_from_slice(&[IAC, DONT, opt]);
                }
                _ => {}
            },
            // WONT / DONT: accept silently.
            _ => {}
        }
    }

    fn subnegotiation(&mut self, sub: &[u8], fed: &mut Fed) {
        let [COM_PORT, cmd, value @ ..] = sub else { return };
        let reply: Option<Vec<u8>> = match *cmd {
            SIGNATURE => Some(format!("periphsim {}", env!("CARGO_PKG_VERSION")).into_bytes()),
            SET_BAUDRATE if value.len() == 4 => {
                let baud = u32::from_be_bytes([value[0], value[1], value[2], value[3]]);
                if baud != 0 {
                    self.client.baud = baud;
                }
                Some(self.client.baud.to_be_bytes().to_vec())
            }
            SET_DATASIZE if value.len() == 1 => {
                if value[0] != 0 {
                    self.client.data_bits = value[0];
                }
                Some(vec![self.client.data_bits])
            }
            SET_PARITY if value.len() == 1 => {
                if value[0] != 0 {
                    self.client.parity = value[0];
                }
                Some(vec![self.client.parity])
            }
            SET_STOPSIZE if value.len() == 1 => {
                if value[0] != 0 {
                    self.client.stop = value[0];
                }
                Some(vec![self.client.stop])
            }
            SET_CONTROL if value.len() == 1 => Some(vec![self.control(value[0])]),
            NOTIFY_LINESTATE => Some(vec![LINE_STATE]),
            NOTIFY_MODEMSTATE => Some(vec![MODEM_STATE]),
            FLOWCONTROL_SUSPEND | FLOWCONTROL_RESUME => None,
            SET_MODEMSTATE_MASK => {
                fed.reply.extend_from_slice(&[IAC, SB, COM_PORT, SET_MODEMSTATE_MASK + SERVER_OFFSET]);
                escape_into(value, &mut fed.reply);
                fed.reply.extend_from_slice(&[IAC, SE]);
                modem_state(&mut fed.reply);
                None
            }
            SET_LINESTATE_MASK | PURGE_DATA => Some(value.to_vec()),
            // Unknown command: echo it back so a waiting client does not stall.
            _ => Some(value.to_vec()),
        };
        if let Some(v) = reply {
            fed.reply.extend_from_slice(&[IAC, SB, COM_PORT, cmd + SERVER_OFFSET]);
            escape_into(&v, &mut fed.reply);
            fed.reply.extend_from_slice(&[IAC, SE]);
        }
        if *cmd == SET_STOPSIZE && value.iter().any(|&v| v != 0) {
            fed.notes.push(self.line_note());
        }
    }

    /// Note after the client set the line. Clients send baud, data bits, parity and stop bits one
    /// by one in that order (pyserial and most others), so the note follows the last one.
    fn line_note(&self) -> String {
        if self.client == self.device {
            format!("client set {} (matches the device)", self.client.describe())
        } else {
            format!(
                "client set {} but the device is {}: a real device would not understand it",
                self.client.describe(),
                self.device.describe()
            )
        }
    }

    /// SET-CONTROL: flow control, break, DTR and RTS. Queries answer the current state.
    fn control(&mut self, v: u8) -> u8 {
        match v {
            0 => self.flow,
            1..=3 => {
                self.flow = v;
                v
            }
            4 => 6, // break: off
            7 => {
                if self.dtr {
                    8
                } else {
                    9
                }
            }
            8 | 9 => {
                self.dtr = v == 8;
                v
            }
            10 => {
                if self.rts {
                    11
                } else {
                    12
                }
            }
            11 | 12 => {
                self.rts = v == 11;
                v
            }
            13 => 14, // inbound flow control: none
            _ => v,
        }
    }
}

/// Unsolicited NOTIFY-MODEMSTATE with the lines the device holds up.
fn modem_state(out: &mut Vec<u8>) {
    out.extend_from_slice(&[IAC, SB, COM_PORT, NOTIFY_MODEMSTATE + SERVER_OFFSET, MODEM_STATE, IAC, SE]);
}

/// Telnet escaping for data going to the client: 0xFF is doubled.
pub(crate) fn escape(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 4);
    escape_into(data, &mut out);
    out
}

fn escape_into(data: &[u8], out: &mut Vec<u8>) {
    for &b in data {
        out.push(b);
        if b == IAC {
            out.push(IAC);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        Session::new(Line::new(9600, 8, Parity::None, 1), Flow::None)
    }

    #[test]
    fn data_passes_and_iac_is_unescaped() {
        let mut s = session();
        let fed = s.feed(&[b'A', IAC, IAC, b'B']);
        assert_eq!(fed.data, vec![b'A', 0xFF, b'B']);
        assert!(fed.reply.is_empty());
        assert_eq!(escape(&[1, 0xFF, 2]), vec![1, 0xFF, 0xFF, 2]);
    }

    #[test]
    fn commands_split_across_chunks() {
        let mut s = session();
        let mut msg = vec![b'x', IAC, SB, COM_PORT, SET_BAUDRATE];
        msg.extend_from_slice(&19200u32.to_be_bytes());
        msg.extend_from_slice(&[IAC, SE, b'y']);
        let mut data = vec![];
        let mut reply = vec![];
        for b in msg {
            let fed = s.feed(&[b]);
            data.extend(fed.data);
            reply.extend(fed.reply);
        }
        assert_eq!(data, b"xy");
        let mut want = vec![IAC, SB, COM_PORT, SET_BAUDRATE + 100];
        want.extend_from_slice(&19200u32.to_be_bytes());
        want.extend_from_slice(&[IAC, SE]);
        assert_eq!(reply, want);
        assert_eq!(s.client.baud, 19200);
    }

    #[test]
    fn negotiation_does_not_loop() {
        let mut s = session();
        let hello = s.greeting();
        assert!(hello.windows(3).any(|w| w == [IAC, DO, COM_PORT]));
        // The client agrees to everything we asked: only the modem state notification follows.
        let fed = s.feed(&[IAC, WILL, BINARY, IAC, DO, BINARY, IAC, WILL, COM_PORT, IAC, DO, SGA]);
        assert_eq!(fed.reply, vec![IAC, SB, COM_PORT, NOTIFY_MODEMSTATE + 100, MODEM_STATE, IAC, SE]);
        assert!(s.feed(&[IAC, WILL, COM_PORT]).reply.is_empty());
        // Unknown options are refused once.
        assert_eq!(s.feed(&[IAC, DO, ECHO]).reply, vec![IAC, WONT, ECHO]);
        assert!(s.feed(&[IAC, DO, ECHO]).reply.is_empty());
    }

    #[test]
    fn mismatch_is_reported() {
        let mut s = session();
        let set = |cmd: u8, v: &[u8]| {
            let mut m = vec![IAC, SB, COM_PORT, cmd];
            m.extend(escape(v));
            m.extend_from_slice(&[IAC, SE]);
            m
        };
        s.feed(&set(SET_BAUDRATE, &9600u32.to_be_bytes()));
        let fed = s.feed(&set(SET_STOPSIZE, &[1]));
        assert!(fed.notes[0].contains("matches"), "{:?}", fed.notes);
        s.feed(&set(SET_BAUDRATE, &115200u32.to_be_bytes()));
        let fed = s.feed(&set(SET_STOPSIZE, &[1]));
        assert!(fed.notes[0].contains("would not understand"), "{:?}", fed.notes);
        // A baud rate containing 0xFF is escaped in the answer.
        let fed = s.feed(&set(SET_BAUDRATE, &[0, 0, 0xFF, 0xFF]));
        assert_eq!(s.client.baud, 0xFFFF);
        assert!(fed.reply.windows(2).any(|w| w == [IAC, IAC]));
    }
}
