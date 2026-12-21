// mplex: many streams on one connection. There are no windows, so a side can't tell the
// other to wait. A stream whose data nobody uses is cut off instead, before it fills the
// memory.

use crate::frame::{Header, Kind};

/// The most data in a message that is sent. The protocol would allow 1 MiB.
const LARGEST_PIECE: usize = 64 * 1024;

/// The most streams that this side has open at a time.
const MOST_OPENED: usize = 256;

/// How much of this side's choices are left to its user.
#[derive(Clone, Copy)]
pub struct Config {
    /// A stream with more bytes than this that weren't `consumed` is cut off when the next
    /// ones come.
    pub most_unread: usize,
    /// How many streams the other side may have open at a time.
    pub most_streams: usize,
}

/// What happened on a connection. Streams have numbers that this side has given them, which
/// aren't those that the other side sees.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Event {
    /// The other side opened a stream.
    Opened(u32),
    /// Bytes came on a stream. Call `consumed` once they are used.
    Data(u32, Vec<u8>),
    /// The other side won't send more on a stream.
    Finished(u32),
    /// A stream is gone. The other side has cut it off, or this one has, because too many
    /// of its bytes weren't used.
    Reset(u32),
}

/// The other side broke the protocol. The connection has to be closed. mplex has no words
/// to tell the other side.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BrokenRules;

struct Stream {
    id: u32,
    /// Whether this side opened it, and its number in messages.
    ours: bool,
    number: u64,
    /// How many bytes have come and weren't used, and whether that were too many when the
    /// last bytes came in.
    unread: usize,
    is_full: bool,
    /// How many bytes are in the output.
    waiting: usize,
    finished: bool,
    remote_finished: bool,
}

pub struct Mplex {
    config: Config,
    next: u32,
    streams: Vec<Stream>,
    /// The start of a header.
    input: Vec<u8>,
    output: Vec<u8>,
    /// The stream whose data comes, or 0 if it is for none, and how much of it is left.
    data_stream: u32,
    data_left: u32,
    broken: bool,
}

fn put(output: &mut Vec<u8>, kind: Kind, by_opener: bool, number: u64, length: u32) {
    let header = Header {
        kind,
        by_opener,
        number,
        length,
    };
    header.write(output);
}

impl Mplex {
    pub fn new(config: Config) -> Mplex {
        Mplex {
            config,
            next: 1,
            streams: Vec::new(),
            input: Vec::new(),
            output: Vec::new(),
            data_stream: 0,
            data_left: 0,
            broken: false,
        }
    }

    /// What has to be sent, in the order of the calls that led to it. Send it before you
    /// receive more, or a side that never reads can fill the memory with answers.
    pub fn take_output(&mut self) -> Vec<u8> {
        for stream in self.streams.iter_mut() {
            stream.waiting = 0;
        }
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

    /// This side's name for the stream of a message, or 0 if there is none.
    fn id_of(&self, ours: bool, number: u64) -> u32 {
        for stream in &self.streams {
            if stream.ours == ours && stream.number == number {
                return stream.id;
            }
        }
        0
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
            Some(stream) => stream.finished && stream.remote_finished,
            None => false,
        };
        if is_over {
            self.remove(id);
        }
    }

    /// Adds a stream, unless its side has too many or all ids are used.
    fn add(&mut self, ours: bool, number: Option<u64>) -> Option<u32> {
        let most = if ours {
            MOST_OPENED
        } else {
            self.config.most_streams
        };
        let mut count = 0usize;
        for stream in &self.streams {
            if stream.ours == ours {
                count = count.saturating_add(1);
            }
        }
        if count >= most {
            return None;
        }
        let id = self.next;
        self.next = id.checked_add(1)?;
        self.streams.push(Stream {
            id,
            ours,
            number: number.unwrap_or(id as u64),
            unread: 0,
            is_full: false,
            waiting: 0,
            finished: false,
            remote_finished: false,
        });
        Some(id)
    }

    /// Opens a stream, unless too many are open or all ids are used.
    pub fn open(&mut self) -> Option<u32> {
        if self.broken {
            return None;
        }
        let id = self.add(true, None)?;
        put(&mut self.output, Kind::Open, true, id as u64, 0);
        Some(id)
    }

    /// Sends bytes on a stream. It gives whether the stream still takes them.
    pub fn send(&mut self, id: u32, bytes: &[u8]) -> bool {
        let mut output = std::mem::take(&mut self.output);
        let sent = match self.find(id) {
            Some(stream) if !stream.finished => {
                for piece in bytes.chunks(LARGEST_PIECE) {
                    let length = piece.len() as u32;
                    put(&mut output, Kind::Data, stream.ours, stream.number, length);
                    output.extend_from_slice(piece);
                }
                stream.waiting = stream.waiting.saturating_add(bytes.len());
                true
            }
            _ => false,
        };
        self.output = output;
        sent
    }

    /// How many bytes of a stream wait for `take_output`.
    pub fn waiting(&mut self, id: u32) -> usize {
        match self.find(id) {
            Some(stream) => stream.waiting,
            None => 0,
        }
    }

    /// Ends this side's half of a stream.
    pub fn finish(&mut self, id: u32) {
        let mut output = std::mem::take(&mut self.output);
        if let Some(stream) = self.find(id) {
            if !stream.finished {
                stream.finished = true;
                put(&mut output, Kind::Close, stream.ours, stream.number, 0);
            }
        }
        self.output = output;
        self.remove_if_over(id);
    }

    /// Cuts a stream off.
    pub fn reset(&mut self, id: u32) {
        let mut output = std::mem::take(&mut self.output);
        if let Some(stream) = self.find(id) {
            put(&mut output, Kind::Reset, stream.ours, stream.number, 0);
        }
        self.output = output;
        self.remove(id);
    }

    /// Says that bytes of a stream were used, so that they no longer count as unread.
    pub fn consumed(&mut self, id: u32, size: usize) {
        if let Some(stream) = self.find(id) {
            stream.unread = stream.unread.saturating_sub(size);
        }
    }

    /// Takes in bytes, and gives what they lead to. After an error it takes no more.
    pub fn receive(&mut self, bytes: &[u8]) -> Result<Vec<Event>, BrokenRules> {
        if self.broken {
            return Err(BrokenRules);
        }
        // Only what came before counts, since nobody could use these bytes yet.
        let most = self.config.most_unread;
        for stream in self.streams.iter_mut() {
            stream.is_full = stream.unread > most;
        }
        let mut events = Vec::new();
        let mut input = std::mem::take(&mut self.input);
        input.extend_from_slice(bytes);
        let mut rest = &input[..];
        // Every round takes what is there of a message's data, and then the next header,
        // which has two bytes at least. So there are enough rounds.
        for _ in 0..input.len() {
            rest = self.receive_data(rest, &mut events);
            if self.data_left > 0 {
                break;
            }
            let is_good = match Header::read(rest) {
                Ok(Some((header, after))) => {
                    rest = after;
                    self.receive_header(&header, &mut events)
                }
                Ok(None) => break,
                Err(_) => false,
            };
            if !is_good {
                self.broken = true;
                return Err(BrokenRules);
            }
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
        if size == 0 {
            return bytes;
        }
        self.data_left = self.data_left.saturating_sub(size as u32);
        let id = self.data_stream;
        let is_full = match self.find(id) {
            Some(stream) => {
                stream.unread = stream.unread.saturating_add(size);
                stream.is_full
            }
            None => return rest,
        };
        if is_full {
            self.reset(id);
            events.push(Event::Reset(id));
        } else {
            events.push(Event::Data(id, data.to_vec()));
        }
        rest
    }

    /// Handles a header, and gives whether it keeps to the rules. If the stream is unknown,
    /// it was cut off by this side a moment ago, and what still comes for it is dropped.
    fn receive_header(&mut self, header: &Header, events: &mut Vec<Event>) -> bool {
        let id = self.id_of(!header.by_opener, header.number);
        // Only data has a use for what follows. A new stream's name is dropped.
        self.data_stream = 0;
        self.data_left = header.length;
        match header.kind {
            Kind::Open => {
                if id != 0 {
                    return false;
                }
                match self.add(false, Some(header.number)) {
                    Some(id) => events.push(Event::Opened(id)),
                    None => put(&mut self.output, Kind::Reset, false, header.number, 0),
                }
            }
            Kind::Data => {
                // What comes after the end is dropped, as it is once the stream is over.
                if let Some(stream) = self.find(id) {
                    if !stream.remote_finished {
                        self.data_stream = id;
                    }
                }
            }
            Kind::Close => {
                let mut is_new = false;
                if let Some(stream) = self.find(id) {
                    is_new = !stream.remote_finished;
                    stream.remote_finished = true;
                }
                if is_new {
                    events.push(Event::Finished(id));
                    self.remove_if_over(id);
                }
            }
            Kind::Reset => {
                if id != 0 {
                    self.remove(id);
                    events.push(Event::Reset(id));
                }
            }
        }
        true
    }
}
