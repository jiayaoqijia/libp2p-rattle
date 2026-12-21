// A whole libp2p connection over TCP: both sides agree on Noise, prove who they are, agree
// on yamux, and then agree on a protocol for each stream. Bytes come in, and bytes and
// events go out.
//
// A side with only one protocol to propose doesn't wait for the answer, which saves a round
// trip each for Noise, yamux and most streams.

use multistream::{Negotiation, Outcome};
use noise::{Entropy, NoiseError, Opening, Session};
use p2p_address::{PeerId, PublicKey, SecretKey};
use yamux::{Config, Yamux};

pub const NOISE: &[u8] = b"/noise";
pub const YAMUX: &[u8] = b"/yamux/1.0.0";

/// Why a connection can't go on. It has to be closed, after what `take_output` gives was
/// sent.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConnectionError {
    /// The other side doesn't speak Noise or yamux.
    Protocol,
    Noise(NoiseError),
    /// The other side broke yamux's rules.
    Yamux,
    /// The connection had failed before.
    Closed,
}

/// What happened on a connection.
#[derive(Clone, PartialEq, Eq)]
pub enum Event {
    /// The other side has proved who it is.
    Secured(PublicKey),
    /// Streams can be opened now.
    Ready,
    /// Both sides speak this protocol on a stream, which this side has opened or not.
    Opened {
        stream: u32,
        protocol: Vec<u8>,
        ours: bool,
    },
    /// The other side speaks none of the protocols that were proposed for a stream.
    Refused(u32),
    /// Bytes came on a stream. Call `consumed` once they are used.
    Data(u32, Vec<u8>),
    /// The other side won't send more on a stream.
    Finished(u32),
    /// The other side has cut a stream off.
    Reset(u32),
    /// The other side takes no new streams.
    GoAway(u32),
}

struct Stream {
    id: u32,
    ours: bool,
    /// Until both sides agree on a protocol.
    negotiation: Option<Negotiation>,
    /// What this side proposed.
    protocols: Vec<Vec<u8>>,
    finished: bool,
    remote_finished: bool,
}

pub struct Connection {
    dialed: bool,
    /// What the other side may open streams for.
    accepts: Vec<Vec<u8>>,
    /// The steps before the streams. Each is there until it is over.
    security: Option<Negotiation>,
    opening: Option<Opening>,
    session: Option<Session>,
    muxer: Option<Negotiation>,
    yamux: Yamux,
    ready: bool,
    broken: bool,
    streams: Vec<Stream>,
    output: Vec<u8>,
}

impl Connection {
    fn new(dialed: bool, opening: Opening, accepts: Vec<Vec<u8>>, config: Config) -> Connection {
        Connection {
            dialed,
            accepts,
            security: None,
            opening: Some(opening),
            session: None,
            muxer: None,
            yamux: Yamux::new(dialed, config),
            ready: false,
            broken: false,
            streams: Vec::new(),
            output: Vec::new(),
        }
    }

    /// Starts a connection to a node that was dialed, whose id is checked if it is known.
    pub fn dial(
        identity: &SecretKey,
        expected: Option<PeerId>,
        entropy: &Entropy,
        accepts: Vec<Vec<u8>>,
        config: Config,
    ) -> Result<Connection, ConnectionError> {
        let mut output = Vec::new();
        let security = Negotiation::dial(vec![NOISE.to_vec()], &mut output);
        let opening = match Opening::dial(identity, expected, entropy, &mut output) {
            Ok(opening) => opening,
            Err(error) => return Err(ConnectionError::Noise(error)),
        };
        let mut connection = Connection::new(true, opening, accepts, config);
        connection.security = Some(security);
        connection.output = output;
        Ok(connection)
    }

    /// Waits for the first bytes of a node that has dialed.
    pub fn listen(
        identity: &SecretKey,
        entropy: &Entropy,
        accepts: Vec<Vec<u8>>,
        config: Config,
    ) -> Result<Connection, ConnectionError> {
        let opening = match Opening::listen(identity, entropy) {
            Ok(opening) => opening,
            Err(error) => return Err(ConnectionError::Noise(error)),
        };
        let mut connection = Connection::new(false, opening, accepts, config);
        connection.security = Some(Negotiation::listen(vec![NOISE.to_vec()]));
        Ok(connection)
    }

    /// Whether streams can be opened.
    pub fn is_ready(&self) -> bool {
        self.ready && !self.broken
    }

    /// The bytes that have to be sent. Take and send them before you receive more.
    pub fn take_output(&mut self) -> Vec<u8> {
        let frames = self.yamux.take_output();
        if !frames.is_empty() {
            if let Some(session) = &mut self.session {
                if session.send(&frames, &mut self.output).is_err() {
                    self.broken = true;
                }
            }
        }
        std::mem::take(&mut self.output)
    }

    /// Takes in bytes, and gives what they lead to.
    pub fn receive(&mut self, bytes: &[u8]) -> Result<Vec<Event>, ConnectionError> {
        if self.broken {
            return Err(ConnectionError::Closed);
        }
        let mut events = Vec::new();
        match self.receive_layers(bytes, &mut events) {
            Ok(()) => Ok(events),
            Err(error) => {
                self.broken = true;
                Err(error)
            }
        }
    }

    fn receive_layers(
        &mut self,
        bytes: &[u8],
        events: &mut Vec<Event>,
    ) -> Result<(), ConnectionError> {
        let mut wire = bytes.to_vec();
        if let Some(mut negotiation) = self.security.take() {
            match negotiation.receive(&wire, &mut self.output) {
                Outcome::Waiting => {
                    self.security = Some(negotiation);
                    return Ok(());
                }
                Outcome::Agreed(_, rest) => wire = rest,
                Outcome::Failed => return Err(ConnectionError::Protocol),
            }
        }
        if let Some(mut opening) = self.opening.take() {
            match opening.receive(&wire, &mut self.output) {
                Ok(None) => {
                    self.opening = Some(opening);
                    return Ok(());
                }
                Ok(Some(session)) => self.secure(session, events)?,
                Err(error) => return Err(ConnectionError::Noise(error)),
            }
            wire = Vec::new();
        }
        let mut text = Vec::new();
        match &mut self.session {
            Some(session) => {
                if let Err(error) = session.receive(&wire, &mut text) {
                    return Err(ConnectionError::Noise(error));
                }
            }
            None => return Err(ConnectionError::Closed),
        }
        if let Some(mut negotiation) = self.muxer.take() {
            let mut answer = Vec::new();
            let outcome = negotiation.receive(&text, &mut answer);
            self.encrypt(&answer)?;
            match outcome {
                Outcome::Waiting => {
                    self.muxer = Some(negotiation);
                    return Ok(());
                }
                Outcome::Agreed(_, rest) => text = rest,
                Outcome::Failed => return Err(ConnectionError::Protocol),
            }
            self.ready = true;
            events.push(Event::Ready);
        }
        match self.yamux.receive(&text) {
            Ok(happened) => {
                for event in happened {
                    self.pass_on(event, events);
                }
                Ok(())
            }
            Err(_) => Err(ConnectionError::Yamux),
        }
    }

    fn encrypt(&mut self, text: &[u8]) -> Result<(), ConnectionError> {
        match &mut self.session {
            Some(session) => match session.send(text, &mut self.output) {
                Ok(()) => Ok(()),
                Err(error) => Err(ConnectionError::Noise(error)),
            },
            None => Err(ConnectionError::Closed),
        }
    }

    /// Goes on with the choice of a multiplexer once the handshake is over.
    fn secure(&mut self, session: Session, events: &mut Vec<Event>) -> Result<(), ConnectionError> {
        events.push(Event::Secured(*session.remote()));
        self.session = Some(session);
        let protocols = vec![YAMUX.to_vec()];
        if self.dialed {
            let mut proposal = Vec::new();
            self.muxer = Some(Negotiation::dial(protocols, &mut proposal));
            self.encrypt(&proposal)
        } else {
            self.muxer = Some(Negotiation::listen(protocols));
            Ok(())
        }
    }

    fn stream(&mut self, id: u32) -> Option<&mut Stream> {
        for stream in self.streams.iter_mut() {
            if stream.id == id {
                return Some(stream);
            }
        }
        None
    }

    fn remove(&mut self, id: u32) {
        let streams = std::mem::take(&mut self.streams);
        for stream in streams {
            if stream.id != id {
                self.streams.push(stream);
            }
        }
    }

    fn remove_if_over(&mut self, id: u32) {
        let is_over = match self.stream(id) {
            Some(stream) => stream.finished && stream.remote_finished,
            None => false,
        };
        if is_over {
            self.remove(id);
        }
    }

    /// Handles an event of yamux, which may be part of the choice of a protocol.
    fn pass_on(&mut self, event: yamux::Event, events: &mut Vec<Event>) {
        match event {
            yamux::Event::Opened(id) => {
                let accepts = self.accepts.clone();
                self.streams.push(Stream {
                    id,
                    ours: false,
                    negotiation: Some(Negotiation::listen(accepts)),
                    protocols: Vec::new(),
                    finished: false,
                    remote_finished: false,
                });
            }
            yamux::Event::Data(id, data) => self.pass_data(id, data, events),
            yamux::Event::Finished(id) => {
                let is_open = match self.stream(id) {
                    Some(stream) => {
                        stream.remote_finished = true;
                        stream.negotiation.is_none()
                    }
                    None => return,
                };
                if is_open {
                    events.push(Event::Finished(id));
                    self.remove_if_over(id);
                } else {
                    // It ended before both agreed on a protocol.
                    self.refuse(id, events);
                }
            }
            yamux::Event::Reset(id) => {
                let was_known = match self.stream(id) {
                    Some(stream) => stream.negotiation.is_none() || stream.ours,
                    None => false,
                };
                self.remove(id);
                if was_known {
                    events.push(Event::Reset(id));
                }
            }
            yamux::Event::GoAway(reason) => events.push(Event::GoAway(reason)),
            yamux::Event::Pong(_) => {}
        }
    }

    fn pass_data(&mut self, id: u32, data: Vec<u8>, events: &mut Vec<Event>) {
        let Some(stream) = self.stream(id) else {
            return;
        };
        let Some(mut negotiation) = stream.negotiation.take() else {
            events.push(Event::Data(id, data));
            return;
        };
        let ours = stream.ours;
        let mut answer = Vec::new();
        match negotiation.receive(&data, &mut answer) {
            Outcome::Waiting => {
                stream.negotiation = Some(negotiation);
                self.yamux.consumed(id, data.len());
                self.yamux.send(id, &answer);
            }
            Outcome::Agreed(place, rest) => {
                let proposed = std::mem::take(&mut stream.protocols);
                let known = if ours { &proposed } else { &self.accepts };
                let protocol = match known.get(place) {
                    Some(protocol) => protocol.clone(),
                    None => Vec::new(),
                };
                self.yamux
                    .consumed(id, data.len().saturating_sub(rest.len()));
                self.yamux.send(id, &answer);
                events.push(Event::Opened {
                    stream: id,
                    protocol,
                    ours,
                });
                if !rest.is_empty() {
                    events.push(Event::Data(id, rest));
                }
            }
            Outcome::Failed => self.refuse(id, events),
        }
    }

    /// Gives up on a stream without a protocol.
    fn refuse(&mut self, id: u32, events: &mut Vec<Event>) {
        let ours = match self.stream(id) {
            Some(stream) => stream.ours,
            None => false,
        };
        self.remove(id);
        self.yamux.reset(id);
        if ours {
            events.push(Event::Refused(id));
        }
    }

    // Streams.

    /// Opens a stream for one of these protocols, the best one first. `Opened` or `Refused`
    /// tells how it went.
    pub fn open(&mut self, protocols: Vec<Vec<u8>>) -> Option<u32> {
        if !self.is_ready() {
            return None;
        }
        let id = self.yamux.open()?;
        let mut proposal = Vec::new();
        let negotiation = Negotiation::dial(protocols.clone(), &mut proposal);
        self.yamux.send(id, &proposal);
        self.streams.push(Stream {
            id,
            ours: true,
            negotiation: Some(negotiation),
            protocols,
            finished: false,
            remote_finished: false,
        });
        Some(id)
    }

    /// Sends bytes on a stream. It gives whether the stream takes them, which it does once
    /// both agree on a protocol, or before if this side has proposed only one.
    pub fn send(&mut self, id: u32, bytes: &[u8]) -> bool {
        let takes = match self.stream(id) {
            Some(stream) => {
                stream.negotiation.is_none() || (stream.ours && stream.protocols.len() == 1)
            }
            None => false,
        };
        takes && self.yamux.send(id, bytes)
    }

    /// How many bytes wait because the other side hasn't read what came before. If they
    /// are too many, it is best to cut the stream off.
    pub fn waiting(&mut self, id: u32) -> usize {
        self.yamux.waiting(id)
    }

    /// Says that so many bytes of a stream were used, so that more may come.
    pub fn consumed(&mut self, id: u32, size: usize) {
        self.yamux.consumed(id, size);
    }

    /// Ends this side's half of a stream.
    pub fn finish(&mut self, id: u32) {
        if let Some(stream) = self.stream(id) {
            stream.finished = true;
        }
        self.yamux.finish(id);
        self.remove_if_over(id);
    }

    /// Cuts a stream off.
    pub fn reset(&mut self, id: u32) {
        self.remove(id);
        self.yamux.reset(id);
    }

    /// Tells the other side that the connection ends for a reason, which is 0 if all is
    /// well.
    pub fn go_away(&mut self, reason: u32) {
        if self.is_ready() {
            self.yamux.go_away(reason);
        }
    }
}
