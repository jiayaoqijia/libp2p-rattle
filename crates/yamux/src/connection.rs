// yamux: many streams on one connection, each with its own window, so that a slow reader
// of one stream doesn't stop the others.

use crate::frame::{ACK, DATA, FIN, GO_AWAY, HEADER, Header, PING, RST, SYN, WINDOW};

/// How much a side may send on a new stream before it is told more.
pub const FIRST_WINDOW: u32 = 256 * 1024;

/// The most data in a frame that is sent. Small frames let the streams take turns.
const LARGEST_FRAME: usize = 16 * 1024;

/// The most streams that this side opens before the other has accepted any of them.
const MOST_UNACCEPTED: usize = 256;

/// How much of this side's choices are left to its user.
#[derive(Clone, Copy)]
pub struct Config {
    /// How many bytes of a stream may wait to be read. It is at least 256 KiB.
    pub window: u32,
    /// How many streams the other side may have open at a time.
    pub most_streams: usize,
}

/// What happened on a connection.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Event {
    /// The other side opened a stream.
    Opened(u32),
    /// Bytes came on a stream. Call `consumed` once they are used, which lets the other
    /// side send more.
    Data(u32, Vec<u8>),
    /// The other side won't send more on a stream.
    Finished(u32),
    /// A stream was cut off by the other side, and is gone.
    Reset(u32),
    /// The other side answered a ping with this number.
    Pong(u32),
    /// The other side takes no new streams, for a reason that is 0 if all is well.
    GoAway(u32),
}

/// The other side broke the protocol. The connection has to be closed, after what
/// `take_output` gives was sent.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BrokenRules;

pub(crate) struct Stream {
    id: u32,
    /// Whether the other side knows of the stream.
    accepted: bool,
    /// How much may still be sent, and how much may still come.
    send_window: u32,
    receive_window: u32,
    /// How much was used up since the last update of the window.
    used: u32,
    /// What waits for the window to open, after `gone` bytes that were sent. Those are
    /// dropped only once they are more than half of the vector: dropping them moves all the
    /// others, and an update of the window may let out as little as one byte.
    pub(crate) waiting: Vec<u8>,
    gone: usize,
    /// Whether this side ends the stream after what waits, and whether it has said so.
    finishes: bool,
    finished: bool,
    remote_finished: bool,
}

impl Stream {
    /// How many bytes wait for the window to open.
    fn left(&self) -> usize {
        self.waiting.len().saturating_sub(self.gone)
    }

    /// Whether both sides have finished it.
    fn is_over(&self) -> bool {
        self.finished && self.remote_finished
    }
}

pub struct Yamux {
    config: Config,
    /// Whether this side dialed. Its streams then have odd numbers.
    dialed: bool,
    next: u32,
    pub(crate) streams: Vec<Stream>,
    /// The start of a header.
    input: Vec<u8>,
    output: Vec<u8>,
    /// The stream whose data comes, and how much of it is left.
    data_stream: u32,
    data_left: u32,
    remote_left: bool,
    broken: bool,
}

/// The end of a stream's data, and the same with the first frame of a stream.
fn finish_if_done(stream: &mut Stream, output: &mut Vec<u8>) {
    if stream.finishes && !stream.finished && stream.left() == 0 {
        stream.finished = true;
        let header = Header {
            kind: DATA,
            flags: FIN,
            stream: stream.id,
            length: 0,
        };
        header.write(output);
    }
}

/// Sends as much as the window allows. What that costs depends on what it lets out, and not
/// on what still waits: no more bytes are moved than were sent since the last time.
fn flush(stream: &mut Stream, output: &mut Vec<u8>) {
    let size = stream.left().min(stream.send_window as usize);
    if size > 0 {
        let end = stream.gone.saturating_add(size);
        if let Some(data) = stream.waiting.get(stream.gone..end) {
            for piece in data.chunks(LARGEST_FRAME) {
                let header = Header {
                    kind: DATA,
                    flags: 0,
                    stream: stream.id,
                    length: piece.len() as u32,
                };
                header.write(output);
                output.extend_from_slice(piece);
            }
        }
        stream.send_window = stream.send_window.saturating_sub(size as u32);
        stream.gone = end;
        if stream.gone > stream.waiting.len() / 2 {
            let gone = stream.gone.min(stream.waiting.len());
            stream.waiting = stream.waiting.split_off(gone);
            stream.gone = 0;
        }
    }
    finish_if_done(stream, output);
}

impl Yamux {
    pub fn new(dialed: bool, config: Config) -> Yamux {
        Yamux {
            config: Config {
                window: config.window.max(FIRST_WINDOW),
                most_streams: config.most_streams,
            },
            dialed,
            next: if dialed { 1 } else { 2 },
            streams: Vec::new(),
            input: Vec::new(),
            output: Vec::new(),
            data_stream: 0,
            data_left: 0,
            remote_left: false,
            broken: false,
        }
    }

    /// What has to be sent, in the order of the calls that led to it. Send it before you
    /// receive more, or a side that never reads can fill the memory with answers.
    pub fn take_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.output)
    }

    fn find(&mut self, id: u32) -> Option<&mut Stream> {
        for stream in self.streams.iter_mut() {
            if stream.id == id {
                return Some(stream);
            }
        }
        None
    }

    fn put(&mut self, kind: u8, flags: u16, stream: u32, length: u32) {
        let header = Header {
            kind,
            flags,
            stream,
            length,
        };
        header.write(&mut self.output);
    }

    fn remove(&mut self, id: u32) {
        let streams = std::mem::take(&mut self.streams);
        for stream in streams {
            if stream.id != id {
                self.streams.push(stream);
            }
        }
    }

    /// Forgets a stream that both sides have finished.
    fn remove_if_over(&mut self, id: u32) {
        let is_over = match self.find(id) {
            Some(stream) => stream.is_over(),
            None => false,
        };
        if is_over {
            self.remove(id);
        }
    }

    fn add(&mut self, id: u32, accepted: bool) {
        self.streams.push(Stream {
            id,
            accepted,
            send_window: FIRST_WINDOW,
            receive_window: self.config.window,
            used: 0,
            waiting: Vec::new(),
            gone: 0,
            finishes: false,
            finished: false,
            remote_finished: false,
        });
    }

    fn is_ours(&self, id: u32) -> bool {
        (id & 1 == 1) == self.dialed
    }

    /// How many streams were opened by this side, or by the other.
    fn count(&self, ours: bool, accepted: bool) -> usize {
        let mut count = 0usize;
        for stream in &self.streams {
            if self.is_ours(stream.id) == ours && stream.accepted == accepted {
                count = count.saturating_add(1);
            }
        }
        count
    }

    /// Opens a stream, unless too many wait to be accepted, the other side goes away, or
    /// all numbers are used.
    pub fn open(&mut self) -> Option<u32> {
        let id = self.next;
        if self.broken || self.remote_left || self.count(true, false) >= MOST_UNACCEPTED {
            return None;
        }
        self.next = id.checked_add(2)?;
        self.add(id, false);
        let more = self.config.window.saturating_sub(FIRST_WINDOW);
        self.put(WINDOW, SYN, id, more);
        Some(id)
    }

    /// Sends bytes on a stream, or keeps them until its window opens. It gives whether the
    /// stream still takes them.
    pub fn send(&mut self, id: u32, bytes: &[u8]) -> bool {
        let mut output = std::mem::take(&mut self.output);
        let sent = match self.find(id) {
            Some(stream) if !stream.finishes => {
                stream.waiting.extend_from_slice(bytes);
                flush(stream, &mut output);
                true
            }
            _ => false,
        };
        self.output = output;
        sent
    }

    /// How many bytes wait for the window of a stream.
    pub fn waiting(&mut self, id: u32) -> usize {
        match self.find(id) {
            Some(stream) => stream.left(),
            None => 0,
        }
    }

    /// Ends this side's half of a stream, after the bytes that wait.
    pub fn finish(&mut self, id: u32) {
        let mut output = std::mem::take(&mut self.output);
        if let Some(stream) = self.find(id) {
            stream.finishes = true;
            finish_if_done(stream, &mut output);
        }
        self.output = output;
        self.remove_if_over(id);
    }

    /// Cuts a stream off.
    pub fn reset(&mut self, id: u32) {
        if self.find(id).is_some() {
            self.remove(id);
            self.put(WINDOW, RST, id, 0);
        }
    }

    /// Says that bytes of a stream were used, so that as many more may come. The other side
    /// hears of it once that is half of the window.
    pub fn consumed(&mut self, id: u32, size: usize) {
        let window = self.config.window;
        let mut more = 0;
        if let Some(stream) = self.find(id) {
            let open = window.saturating_sub(stream.receive_window);
            let used = (stream.used as usize).saturating_add(size);
            stream.used = used.min(open as usize) as u32;
            if stream.used >= window / 2 && !stream.remote_finished {
                more = stream.used;
                stream.receive_window = stream.receive_window.saturating_add(more);
                stream.used = 0;
            }
        }
        if more > 0 {
            self.put(WINDOW, 0, id, more);
        }
    }

    /// Asks the other side for an answer with the same number.
    pub fn ping(&mut self, number: u32) {
        self.put(PING, SYN, 0, number);
    }

    /// Tells the other side to open no more streams. The reason is 0 if all is well.
    pub fn go_away(&mut self, reason: u32) {
        self.put(GO_AWAY, 0, 0, reason);
    }

    fn fail(&mut self) -> Result<Vec<Event>, BrokenRules> {
        self.broken = true;
        self.go_away(1);
        Err(BrokenRules)
    }

    /// Takes in bytes, and gives what they lead to. After an error it takes no more.
    pub fn receive(&mut self, bytes: &[u8]) -> Result<Vec<Event>, BrokenRules> {
        if self.broken {
            return Err(BrokenRules);
        }
        let mut events = Vec::new();
        let mut input = std::mem::take(&mut self.input);
        input.extend_from_slice(bytes);
        let mut rest = &input[..];
        // Every round takes a header, and then what is there of its data.
        for _ in 0..input.len() {
            if self.data_left > 0 {
                rest = self.receive_data(rest, &mut events);
                if self.data_left > 0 {
                    break;
                }
            }
            let Some((header, after)) = rest.split_first_chunk::<HEADER>() else {
                break;
            };
            rest = after;
            let is_good = match Header::read(header) {
                Some(header) => self.receive_header(&header, &mut events),
                None => false,
            };
            if !is_good {
                return self.fail();
            }
        }
        if self.data_left > 0 {
            rest = self.receive_data(rest, &mut events);
        }
        self.input = rest.to_vec();
        Ok(events)
    }

    /// Takes data for the stream that it is for, and gives the bytes after it.
    fn receive_data<'a>(&mut self, bytes: &'a [u8], events: &mut Vec<Event>) -> &'a [u8] {
        let size = bytes.len().min(self.data_left as usize);
        let Some((data, rest)) = bytes.split_at_checked(size) else {
            return bytes;
        };
        self.data_left = self.data_left.saturating_sub(size as u32);
        let id = self.data_stream;
        if size > 0 && self.find(id).is_some() {
            events.push(Event::Data(id, data.to_vec()));
        }
        if self.data_left == 0 {
            self.end_data(events);
        }
        rest
    }

    /// Handles the end that came with the last data.
    fn end_data(&mut self, events: &mut Vec<Event>) {
        let id = self.data_stream;
        if let Some(stream) = self.find(id) {
            if stream.remote_finished {
                events.push(Event::Finished(id));
                self.remove_if_over(id);
            }
        }
    }

    /// Handles a header, and gives whether it keeps to the rules.
    fn receive_header(&mut self, header: &Header, events: &mut Vec<Event>) -> bool {
        match header.kind {
            PING => {
                if header.has(SYN) {
                    self.put(PING, ACK, 0, header.length);
                } else if header.has(ACK) {
                    events.push(Event::Pong(header.length));
                }
                return header.stream == 0;
            }
            GO_AWAY => {
                self.remote_left = true;
                events.push(Event::GoAway(header.length));
                return header.stream == 0;
            }
            _ => {}
        }
        let id = header.stream;
        if id == 0 {
            return false;
        }
        if header.has(SYN) && !self.receive_open(id, header.has(RST), events) {
            return false;
        }
        if header.has(RST) {
            if self.find(id).is_some() {
                self.remove(id);
                events.push(Event::Reset(id));
            }
            // A stream is only cut off by a frame without data.
            return header.kind == WINDOW || header.length == 0;
        }
        self.receive_frame(id, header, events)
    }

    /// Handles a new stream of the other side.
    fn receive_open(&mut self, id: u32, is_cut: bool, events: &mut Vec<Event>) -> bool {
        if self.is_ours(id) || self.find(id).is_some() {
            return false;
        }
        if is_cut {
            return true;
        }
        if self.count(false, true) >= self.config.most_streams {
            self.put(WINDOW, RST, id, 0);
            return true;
        }
        self.add(id, true);
        let more = self.config.window.saturating_sub(FIRST_WINDOW);
        self.put(WINDOW, ACK, id, more);
        events.push(Event::Opened(id));
        true
    }

    /// Handles data or a window for a stream. If the stream is unknown, it was cut off by
    /// this side a moment ago, and what still comes for it is dropped.
    fn receive_frame(&mut self, id: u32, header: &Header, events: &mut Vec<Event>) -> bool {
        if header.flags == 0 && header.length == 0 {
            // It says nothing, so the stream isn't even looked for.
            return true;
        }
        let mut output = std::mem::take(&mut self.output);
        let is_data = header.kind == DATA;
        let mut is_good = true;
        let mut is_finished = false;
        let mut is_over = false;
        if let Some(stream) = self.find(id) {
            if header.has(ACK) {
                stream.accepted = true;
            }
            if is_data {
                // No data may come after the end, and none that the window doesn't allow.
                is_good = header.length <= stream.receive_window
                    && !(stream.remote_finished && header.length > 0);
                stream.receive_window = stream.receive_window.saturating_sub(header.length);
            } else {
                // What is more than fits is dropped, so the window never gets smaller.
                stream.send_window = stream.send_window.saturating_add(header.length);
                flush(stream, &mut output);
            }
            if header.has(FIN) && !stream.remote_finished {
                stream.remote_finished = true;
                is_finished = true;
            }
            is_over = stream.is_over();
        }
        self.output = output;
        if is_data && header.length > 0 {
            self.data_stream = id;
            self.data_left = header.length;
        } else {
            if is_finished {
                events.push(Event::Finished(id));
            }
            if is_over {
                self.remove(id);
            }
        }
        is_good
    }
}
