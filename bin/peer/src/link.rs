// A connection over TCP with one other node, and the streams on it.

use crate::clock::milliseconds;
use crate::ethereum::{GOODBYE, METADATA, PING, STATUS, make_status, respond};
use gossipsub::{PROTOCOLS, Version};
use identify::{IDENTIFY, Info, LARGEST_INFO};
use noise::Entropy;
use p2p_address::{Multiaddr, Part, PeerId, SecretKey};
use p2p_connection::{Connection, Event};
use p2p_wire::{Framed, put_framed, read_framed};
use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use yamux::Config;

const CONFIG: Config = Config {
    window: 1024 * 1024,
    most_streams: 256,
};

/// A peer that lets so many bytes wait is cut off.
const MOST_WAITING: usize = 32 * 1024 * 1024;

/// What a stream is for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The other side's RPCs, and this side's.
    GossipIn,
    GossipOut,
    /// The other side's answer about itself.
    Identify,
    /// A request, which is answered once it has ended.
    Request,
    /// This side's status, and the other's answer to it.
    Status,
}

pub struct Stream {
    id: u32,
    role: Role,
    protocol: Vec<u8>,
    pub input: Vec<u8>,
}

/// What the program has to know of a connection.
pub enum News {
    Secured,
    Identified(Info),
    /// RPCs can be sent, in this version.
    Gossips(Version),
    Rpc(Vec<u8>),
    /// A request was answered, or the other side says goodbye.
    Answered(Vec<u8>),
    /// The other side has answered this side's status with so many bytes.
    Status(usize),
}

pub struct Link {
    socket: TcpStream,
    connection: Connection,
    pub dialed: bool,
    pub address: Multiaddr,
    /// When the connection started.
    pub since: u64,
    /// Who is on the other side, once that is proved.
    pub peer: Option<PeerId>,
    agent: Vec<u8>,
    key: SecretKey,
    pub streams: Vec<Stream>,
    /// What waits for the socket, after `sent` bytes that it has taken. Those are dropped
    /// only once they are more than half, since that moves all the others.
    pub output: Vec<u8>,
    sent: usize,
    gossips: bool,
    /// The digest of the fork that this side has told the other.
    pub digest: Option<[u8; 4]>,
    /// The other side's status, if it has sent one, and the protocol that it used.
    status: Option<(Vec<u8>, Vec<u8>)>,
    pub error: Option<String>,
}

/// The protocols that this side answers.
fn accepted() -> Vec<Vec<u8>> {
    let mut out = vec![IDENTIFY.to_vec()];
    for protocol in PROTOCOLS {
        out.push(protocol.to_vec());
    }
    for protocol in STATUS {
        out.push(protocol.to_vec());
    }
    for protocol in METADATA {
        out.push(protocol.to_vec());
    }
    out.push(PING.to_vec());
    out.push(GOODBYE.to_vec());
    out
}

impl Link {
    pub fn new(
        socket: TcpStream,
        key: &SecretKey,
        entropy: &Entropy,
        dialed: bool,
        address: Multiaddr,
        agent: &[u8],
    ) -> Option<Link> {
        socket.set_nonblocking(true).ok()?;
        socket.set_nodelay(true).ok()?;
        let accepts = accepted();
        let connection = if dialed {
            Connection::dial(key, address.peer(), entropy, accepts, CONFIG)
        } else {
            Connection::listen(key, entropy, accepts, CONFIG)
        };
        Some(Link {
            socket,
            connection: connection.ok()?,
            dialed,
            address,
            since: milliseconds(),
            peer: None,
            agent: agent.to_vec(),
            key: *key,
            streams: Vec::new(),
            output: Vec::new(),
            sent: 0,
            gossips: false,
            digest: None,
            status: None,
            error: None,
        })
    }

    /// The bytes of the IP address.
    pub fn ip(&self) -> Vec<u8> {
        match self.address.parts.first() {
            Some(Part::Ip4(ip)) => ip.to_vec(),
            Some(Part::Ip6(ip)) => ip.to_vec(),
            _ => Vec::new(),
        }
    }

    fn fail(&mut self, reason: &str) {
        if self.error.is_none() {
            self.error = Some(String::from(reason));
        }
    }

    /// Sends what can be sent now, and gives whether that was anything.
    pub fn write(&mut self) -> bool {
        let new = self.connection.take_output();
        self.output.extend_from_slice(&new);
        if self.output.is_empty() {
            return false;
        }
        let rest = self.output.get(self.sent..).unwrap_or(&[]);
        match self.socket.write(rest) {
            Ok(0) => self.fail("the connection takes no more bytes"),
            Ok(size) => {
                self.sent = self.sent.saturating_add(size);
                if self.sent > self.output.len() / 2 {
                    let sent = self.sent.min(self.output.len());
                    self.output = self.output.split_off(sent);
                    self.sent = 0;
                }
                return true;
            }
            Err(error) => {
                if !matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) {
                    self.fail("writing failed");
                }
            }
        }
        if self.output.len().saturating_sub(self.sent) > MOST_WAITING {
            self.fail("the other side is too slow");
        }
        false
    }

    /// Takes in what has come.
    pub fn read(&mut self, buffer: &mut [u8]) -> Vec<News> {
        let mut news = Vec::new();
        // What waits to be sent has to go first, so that it can't pile up.
        if !self.output.is_empty() || self.error.is_some() {
            return news;
        }
        let size = match self.socket.read(buffer) {
            Ok(0) => {
                self.fail("the other side has closed the connection");
                return news;
            }
            Ok(size) => size,
            Err(error) => {
                if !matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) {
                    self.fail("reading failed");
                }
                return news;
            }
        };
        let Some(bytes) = buffer.get(..size) else {
            return news;
        };
        match self.connection.receive(bytes) {
            Ok(events) => {
                for event in events {
                    self.handle(event, &mut news);
                }
            }
            Err(error) => {
                let reason = match error {
                    p2p_connection::ConnectionError::Protocol => "no common protocol",
                    p2p_connection::ConnectionError::Noise(_) => "the encryption failed",
                    p2p_connection::ConnectionError::Yamux => "the multiplexer's rules were broken",
                    p2p_connection::ConnectionError::Closed => "closed",
                };
                self.fail(reason);
            }
        }
        news
    }

    fn handle(&mut self, event: Event, news: &mut Vec<News>) {
        match event {
            Event::Secured(key) => {
                self.peer = Some(key.peer_id());
                news.push(News::Secured);
            }
            Event::Ready => {
                self.connection.open(vec![IDENTIFY.to_vec()]);
                let mut names = Vec::new();
                for protocol in PROTOCOLS {
                    names.push(protocol.to_vec());
                }
                self.connection.open(names);
            }
            Event::Opened {
                stream,
                protocol,
                ours,
            } => self.open(stream, protocol, ours, news),
            Event::Refused(_) => self.fail("the other side refused a stream"),
            Event::Data(id, data) => {
                self.connection.consumed(id, data.len());
                for stream in self.streams.iter_mut() {
                    if stream.id == id {
                        stream.input.extend_from_slice(&data);
                    }
                }
                self.take_messages(news);
            }
            Event::Finished(id) => self.finish(id, news),
            Event::Reset(id) => {
                self.remove(id);
            }
            Event::GoAway(_) => self.fail("the other side goes away"),
        }
    }

    fn open(&mut self, id: u32, protocol: Vec<u8>, ours: bool, news: &mut Vec<News>) {
        let mut version = None;
        for (name, known) in [
            (PROTOCOLS[0], Version::V12),
            (PROTOCOLS[1], Version::V11),
            (PROTOCOLS[2], Version::V10),
        ] {
            if &protocol[..] == name {
                version = Some(known);
            }
        }
        let is_identify = &protocol[..] == IDENTIFY;
        let role = match version {
            Some(_) if ours => Role::GossipOut,
            Some(_) => Role::GossipIn,
            None if ours && is_identify => Role::Identify,
            None if ours => Role::Status,
            None => Role::Request,
        };
        if is_identify && !ours {
            let info = Info {
                key: Some(*self.key.public()),
                addresses: Vec::new(),
                protocols: accepted(),
                observed: Some(self.address.clone()),
                protocol_version: b"eth2/1.0.0".to_vec(),
                agent: self.agent.clone(),
            };
            let mut out = Vec::new();
            put_framed(&mut out, &info.write());
            self.connection.send(id, &out);
            self.connection.finish(id);
            return;
        }
        if role == Role::Status {
            // This side has no chain. So it says the same as the other one, as in its answers,
            // or else a node may ask for a head that nobody has.
            let text = match &self.status {
                Some((known, text)) if *known == protocol => text.clone(),
                _ => make_status(&self.digest.unwrap_or([0; 4]), &protocol),
            };
            self.connection.send(id, &text);
            self.connection.finish(id);
        }
        self.streams.push(Stream {
            id,
            role,
            protocol,
            input: Vec::new(),
        });
        if role == Role::GossipOut {
            self.gossips = true;
            if let Some(version) = version {
                news.push(News::Gossips(version));
            }
            // RPCs may have come before.
            self.take_messages(news);
        }
    }

    fn remove(&mut self, id: u32) -> Option<Stream> {
        let mut found = None;
        let streams = std::mem::take(&mut self.streams);
        for stream in streams {
            if stream.id == id {
                found = Some(stream);
            } else {
                self.streams.push(stream);
            }
        }
        found
    }

    /// Takes whole messages out of what has come on the streams. RPCs wait until this side
    /// can answer them.
    fn take_messages(&mut self, news: &mut Vec<News>) {
        let mut is_bad = false;
        for stream in self.streams.iter_mut() {
            let limit = match stream.role {
                Role::GossipIn if self.gossips => 12_234_442,
                Role::Identify => LARGEST_INFO,
                _ => {
                    // No request is as long, and nobody waits so long for this side.
                    is_bad |= stream.input.len() > 1024 * 1024;
                    continue;
                }
            };
            let input = std::mem::take(&mut stream.input);
            let mut rest = &input[..];
            loop {
                match read_framed(rest, limit) {
                    Framed::Message(message, after) => {
                        rest = after;
                        if stream.role == Role::GossipIn {
                            news.push(News::Rpc(message.to_vec()));
                        } else if let Some(info) = Info::read(message) {
                            news.push(News::Identified(info));
                        }
                    }
                    Framed::Part => break,
                    Framed::Bad => {
                        is_bad = true;
                        break;
                    }
                }
            }
            // A long message comes in many parts, so it isn't moved for each of them.
            stream.input = if rest.len() < input.len() {
                rest.to_vec()
            } else {
                input
            };
        }
        if is_bad {
            self.fail("a message is too long");
        }
    }

    /// Handles the end of a stream, after which a request is whole.
    fn finish(&mut self, id: u32, news: &mut Vec<News>) {
        let Some(stream) = self.remove(id) else {
            return;
        };
        if stream.role == Role::Request {
            if let Some(answer) = respond(&stream.protocol, &stream.input) {
                self.connection.send(id, &answer);
            }
            if stream.protocol == STATUS[0] || stream.protocol == STATUS[1] {
                self.status = Some((stream.protocol.clone(), stream.input.clone()));
            }
            news.push(News::Answered(stream.protocol));
        }
        if stream.role == Role::Status {
            news.push(News::Status(stream.input.len()));
        }
        self.connection.finish(id);
    }

    /// Tells the other side how far this one is, once.
    pub fn send_status(&mut self, digest: &[u8; 4]) {
        if self.digest.is_none() {
            self.digest = Some(*digest);
            self.connection
                .open(vec![STATUS[0].to_vec(), STATUS[1].to_vec()]);
        }
    }

    /// Sends an RPC.
    pub fn send_rpc(&mut self, rpc: &[u8]) {
        let mut id = None;
        for stream in &self.streams {
            if stream.role == Role::GossipOut {
                id = Some(stream.id);
            }
        }
        if let Some(id) = id {
            let mut out = Vec::new();
            put_framed(&mut out, rpc);
            self.connection.send(id, &out);
            if self.connection.waiting(id) > MOST_WAITING {
                self.fail("the other side is too slow");
            }
        }
    }

    pub fn close(&mut self) {
        self.connection.go_away(0);
        self.write();
    }
}
