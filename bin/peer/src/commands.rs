// Runs the peer: connects to nodes, joins the topic that they follow, and shows the blocks
// that come. It has one thread, which goes round all connections.

use crate::clock::{milliseconds, rest};
use crate::ethereum::{Beacon, digest_of, make_block, read_block};
use crate::link::{Link, News};
use gossipsub::{Clock, Config, Event, Gossipsub, Rules, TopicConfig, Verdict};
use noise::Entropy;
use p2p_address::{Multiaddr, Part, SecretKey};
use std::env;
use std::fs::File;
use std::io::{Read, Write, stdout};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::process::ExitCode;
use std::time::Duration;

const USAGE: &str = "\
Joins a gossip topic of Ethereum's consensus network and shows what comes.

peer [OPTIONS] [MULTIADDR]..

MULTIADDR is such as /ip4/10.0.0.1/tcp/9000/p2p/16Uiu2.. or without the /p2p/ part.

  --topic WORD     joins the topics of the peers with this name (beacon_block)
  --messages N     ends well after so many new messages
  --seconds N      ends after this time, which is a failure if messages are missing (60)
  --listen PORT    takes connections too
  --key FILE       takes the node's key from a file with 32 random bytes
  --publish TOPIC  joins this topic, and sends a made-up block to it every second
";

/// A handshake that takes longer has failed.
const LONGEST_HANDSHAKE: u64 = 10_000;

/// Prints a text. Unlike `println!`, this doesn't panic if nobody reads it.
fn print(text: &str) {
    if stdout().write_all(text.as_bytes()).is_err() {
        // There is nobody to tell.
    }
}

struct Options {
    topic: String,
    messages: Option<u64>,
    seconds: u64,
    listen: Option<u16>,
    publish: Option<String>,
    key: Option<String>,
    addresses: Vec<Multiaddr>,
}

fn read_options() -> Option<Options> {
    let mut options = Options {
        topic: String::from("beacon_block"),
        messages: None,
        seconds: 60,
        listen: None,
        publish: None,
        key: None,
        addresses: Vec::new(),
    };
    let mut waits: Option<String> = None;
    for argument in env::args_os().skip(1) {
        let Ok(word) = argument.into_string() else {
            return None;
        };
        let Some(option) = waits.take() else {
            if word.starts_with("--") {
                waits = Some(word);
            } else {
                options.addresses.push(Multiaddr::from_text(&word)?);
            }
            continue;
        };
        match &option[..] {
            "--topic" => options.topic = word,
            "--messages" => options.messages = Some(word.parse::<u64>().ok()?),
            "--seconds" => options.seconds = word.parse::<u64>().ok()?,
            "--listen" => options.listen = Some(word.parse::<u16>().ok()?),
            "--key" => options.key = Some(word),
            "--publish" => options.publish = Some(word),
            _ => return None,
        }
    }
    if waits.is_some() || (options.addresses.is_empty() && options.listen.is_none()) {
        return None;
    }
    Some(options)
}

/// Random bytes from Linux.
struct Source(File);

impl Source {
    fn take(&mut self) -> Option<[u8; 32]> {
        let mut bytes = [0; 32];
        self.0.read_exact(&mut bytes).ok()?;
        Some(bytes)
    }

    fn entropy(&mut self) -> Option<Entropy> {
        Some(Entropy {
            secret: self.take()?,
            ephemeral: self.take()?,
            mask: self.take()?,
        })
    }
}

fn dial(address: &Multiaddr) -> Option<TcpStream> {
    let ip = match address.parts.first()? {
        Part::Ip4(ip) => IpAddr::V4(Ipv4Addr::from(*ip)),
        Part::Ip6(ip) => IpAddr::V6(Ipv6Addr::from(*ip)),
        _ => return None,
    };
    match address.parts.get(1)? {
        Part::Tcp(port) => {
            let socket = SocketAddr::new(ip, *port);
            TcpStream::connect_timeout(&socket, Duration::from_secs(5)).ok()
        }
        _ => None,
    }
}

fn text(bytes: &[u8]) -> String {
    let mut out = String::new();
    for byte in bytes {
        out.push(if byte.is_ascii_graphic() {
            *byte as char
        } else {
            '?'
        });
    }
    out
}

/// All that the program holds while it runs.
struct Node {
    key: SecretKey,
    source: Source,
    links: Vec<Link>,
    gossip: Gossipsub,
    topic: String,
    started: u64,
    clock: Clock,
    messages: u64,
    passed_on: u64,
}

impl Node {
    fn log(&self, words: &str) {
        let time = milliseconds().saturating_sub(self.started);
        print(&format!("{:>7} {words}\n", time));
    }

    fn add(&mut self, socket: TcpStream, dialed: bool, address: Multiaddr) -> Option<()> {
        let entropy = self.source.entropy()?;
        let agent = b"libp2p-rattle/0.1.0";
        let link = Link::new(socket, &self.key, &entropy, dialed, address, agent)?;
        self.links.push(link);
        Some(())
    }

    fn accept(&mut self, listener: &TcpListener) {
        if let Ok((socket, from)) = listener.accept() {
            let ip = match from.ip() {
                IpAddr::V4(ip) => Part::Ip4(ip.octets()),
                IpAddr::V6(ip) => Part::Ip6(ip.octets()),
            };
            let address = Multiaddr {
                parts: vec![ip, Part::Tcp(from.port())],
            };
            self.log(&format!("accepted {}", address.text()));
            self.add(socket, false, address);
        }
    }

    fn handle(&mut self, place: usize, news: News, now: u64) {
        let Some(link) = self.links.get(place) else {
            return;
        };
        let Some(peer) = link.peer else {
            return;
        };
        match news {
            News::Secured => {
                self.log(&format!("noise: secured with {}", peer.text()));
            }
            News::Identified(info) => {
                let agent = text(&info.agent);
                let count = info.protocols.len();
                self.log(&format!("identify: {agent}, {count} protocols"));
            }
            News::Gossips(version) => {
                let (dialed, ip) = (link.dialed, link.ip());
                self.gossip.connect(&peer, version, dialed, &ip, now);
                let name = match version {
                    gossipsub::Version::V10 => "1.0",
                    gossipsub::Version::V11 => "1.1",
                    gossipsub::Version::V12 => "1.2",
                };
                self.log(&format!("gossipsub: version {name}"));
            }
            News::Rpc(rpc) => {
                if self.gossip.receive(&peer, &rpc, &Beacon, now).is_err() {
                    if let Some(link) = self.links.get_mut(place) {
                        link.error = Some(String::from("an RPC can't be read"));
                    }
                }
            }
            News::Status(size) => self.log(&format!("status: an answer of {size} bytes")),
            News::Answered(protocol) => self.log(&format!("answered {}", text(&protocol))),
        }
    }

    fn handle_gossip(&mut self, now: u64) {
        for event in self.gossip.take_events() {
            match event {
                Event::Subscribed(peer, topic) => {
                    let name = text(&topic);
                    if name.contains(&format!("/{}/", self.topic)) {
                        self.log(&format!("{} follows {name}", peer.text()));
                        for link in self.links.iter_mut() {
                            if let (true, Some(digest)) = (link.dialed, digest_of(&topic)) {
                                if link.peer == Some(peer) {
                                    link.send_status(&digest);
                                }
                            }
                        }
                        if !self.gossip.is_subscribed(&topic) {
                            let config = TopicConfig::beacon_block(&self.clock);
                            self.gossip.subscribe(&topic, config, now);
                        }
                    }
                }
                Event::Unsubscribed(..) => {}
                Event::Message { id, data, from, .. } => {
                    self.messages = self.messages.saturating_add(1);
                    let verdict = match read_block(&data) {
                        Some((slot, proposer, size)) => {
                            let from = from.text();
                            self.log(&format!(
                                "block: slot {slot}, proposer {proposer}, {size} bytes, from {from}"
                            ));
                            Verdict::Accept
                        }
                        None => {
                            self.log(&format!("message: {} bytes", data.len()));
                            Verdict::Ignore
                        }
                    };
                    self.gossip.report(&id, verdict, now);
                }
            }
        }
        for (peer, rpc) in self.gossip.take_rpcs() {
            for link in self.links.iter_mut() {
                if link.peer == Some(peer) {
                    link.send_rpc(&rpc);
                }
            }
            if rpc.len() > 200 {
                self.passed_on = self.passed_on.saturating_add(1);
            }
        }
    }

    /// Takes out the connections that have ended.
    fn clean(&mut self, now: u64) {
        let links = std::mem::take(&mut self.links);
        for mut link in links {
            let Some(error) = link.error.take() else {
                self.links.push(link);
                continue;
            };
            link.close();
            if let Some(peer) = &link.peer {
                self.gossip.disconnect(peer, now);
            }
            self.log(&format!("{}: {error}", link.address.text()));
        }
    }

    fn show(&self, now: u64) {
        for topic in self.gossip.subscriptions() {
            let mesh = self.gossip.mesh(&topic);
            self.log(&format!("{}: {} in the mesh", text(&topic), mesh.len()));
            for peer in &mesh {
                let score = self.gossip.score(peer, now).unwrap_or(0.0);
                // Rounded towards zero, to hundredths.
                let points = (score * 100.0) as i64;
                self.log(&format!("  {} has a score of {points}/100", peer.text()));
            }
        }
        self.log(&format!(
            "{} new messages, {} sent, {} connections",
            self.messages,
            self.passed_on,
            self.links.len()
        ));
    }
}

fn run(options: &Options) -> Option<bool> {
    let started = milliseconds();
    let mut source = Source(File::open("/dev/urandom").ok()?);
    let secret = match &options.key {
        Some(path) => Source(File::open(&path[..]).ok()?).take()?,
        None => source.take()?,
    };
    let key = SecretKey::new(&secret, &source.take()?)?;
    let clock = Clock::mainnet();
    let seed = source.take()?;
    let mut node = Node {
        key,
        source,
        links: Vec::new(),
        gossip: Gossipsub::new(Config::ethereum(&clock), &seed, started),
        topic: options.topic.clone(),
        started,
        clock,
        messages: 0,
        passed_on: 0,
    };
    node.log(&format!("this is {}", key.public().peer_id().text()));
    let listener = match options.listen {
        Some(port) => {
            let address = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(0, 0, 0, 0)), port);
            let listener = TcpListener::bind(address).ok()?;
            listener.set_nonblocking(true).ok()?;
            Some(listener)
        }
        None => None,
    };
    for address in &options.addresses {
        match dial(address) {
            Some(socket) => {
                node.log(&format!("connected to {}", address.text()));
                node.add(socket, true, address.clone())?;
            }
            None => node.log(&format!("{} can't be reached", address.text())),
        }
    }
    if let Some(topic) = &options.publish {
        let config = TopicConfig::beacon_block(&clock);
        node.gossip.subscribe(topic.as_bytes(), config, started);
    }
    let mut buffer = vec![0; 65536];
    let mut beat = started;
    let mut published = 0;
    loop {
        let now = milliseconds().max(beat);
        let is_over = now.saturating_sub(started) >= options.seconds.saturating_mul(1000);
        let has_all = match options.messages {
            Some(count) => node.messages >= count,
            None => is_over,
        };
        let is_alone = node.links.is_empty() && listener.is_none();
        if is_over || has_all || is_alone {
            node.show(now);
            for link in node.links.iter_mut() {
                link.close();
            }
            return Some(has_all && !is_alone);
        }
        if let Some(listener) = &listener {
            node.accept(listener);
        }
        let mut is_idle = true;
        for place in 0..node.links.len() {
            let mut news = Vec::new();
            if let Some(link) = node.links.get_mut(place) {
                news = link.read(&mut buffer);
                if link.peer.is_none() && now.saturating_sub(link.since) > LONGEST_HANDSHAKE {
                    link.error = Some(String::from("the handshake takes too long"));
                }
            }
            for item in news {
                is_idle = false;
                node.handle(place, item, now);
            }
        }
        if let Some(topic) = &options.publish {
            if now.saturating_sub(started) / 1000 > published {
                published = published.saturating_add(1);
                let data = make_block(published);
                let id = Beacon.message_id(topic.as_bytes(), &data);
                node.gossip.publish(topic.as_bytes(), &data, &id, now);
            }
        }
        if now.saturating_sub(beat) >= 700 {
            beat = now;
            node.gossip.heartbeat(now);
        }
        node.handle_gossip(now);
        for link in node.links.iter_mut() {
            if link.write() {
                is_idle = false;
            }
        }
        node.clean(now);
        if is_idle {
            rest(2);
        }
    }
}

pub fn main() -> ExitCode {
    let Some(options) = read_options() else {
        print(USAGE);
        return ExitCode::from(2);
    };
    match run(&options) {
        Some(true) => ExitCode::SUCCESS,
        Some(false) => ExitCode::from(1),
        None => {
            print("This can't be started.\n");
            ExitCode::from(1)
        }
    }
}
