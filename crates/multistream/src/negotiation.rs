// multistream-select 1.0: how two nodes agree on the protocol of a connection or a stream.
//
// Both send `/multistream/1.0.0`. Then the one that dialed proposes a protocol, and the
// other repeats its name to accept it, or says `na`. Every message ends with a newline and
// has its length before it.

use p2p_wire::{Framed, put_varint, read_framed};

const VERSION: &[u8] = b"/multistream/1.0.0";
const REFUSAL: &[u8] = b"na";

/// No name of a protocol is longer, with its newline.
const LONGEST: usize = 1024;

/// So many names may be proposed on one stream.
const MOST_PROPOSALS: u32 = 64;

/// How far a negotiation is.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// More bytes are needed.
    Waiting,
    /// Both speak the protocol with this place in the list. The bytes came after the
    /// negotiation, and are the protocol's own.
    Agreed(usize, Vec<u8>),
    /// The other side speaks none of the protocols, or doesn't speak multistream-select.
    Failed,
}

/// One side of a negotiation.
pub struct Negotiation {
    protocols: Vec<Vec<u8>>,
    dials: bool,
    /// Whether the other side has sent the version.
    greeted: bool,
    /// How many proposals were made. The one that dials waits for an answer to the last.
    proposals: u32,
    ended: bool,
    input: Vec<u8>,
}

/// What a message leads to.
enum Step {
    Next,
    Agreed(usize),
    Failed,
}

fn put(out: &mut Vec<u8>, text: &[u8]) {
    put_varint(out, (text.len() as u64).saturating_add(1));
    out.extend_from_slice(text);
    out.push(b'\n');
}

impl Negotiation {
    /// Starts a negotiation as the side that dialed or opened the stream. The first of the
    /// protocols is proposed at once. With only one, the caller may send that protocol's
    /// bytes right after `out`, without waiting for the answer.
    pub fn dial(protocols: Vec<Vec<u8>>, out: &mut Vec<u8>) -> Negotiation {
        put(out, VERSION);
        let mut ended = true;
        if let Some(first) = protocols.first() {
            put(out, first);
            ended = false;
        }
        Negotiation {
            protocols,
            dials: true,
            greeted: false,
            proposals: 1,
            ended,
            input: Vec::new(),
        }
    }

    /// Starts a negotiation as the other side, which answers.
    pub fn listen(protocols: Vec<Vec<u8>>) -> Negotiation {
        Negotiation {
            protocols,
            dials: false,
            greeted: false,
            proposals: 0,
            ended: false,
            input: Vec::new(),
        }
    }

    /// Takes in what the other side sent, and appends the answer to `out`. After `Agreed`
    /// or `Failed` it has no more use.
    pub fn receive(&mut self, bytes: &[u8], out: &mut Vec<u8>) -> Outcome {
        if self.ended {
            return Outcome::Failed;
        }
        let mut input = std::mem::take(&mut self.input);
        input.extend_from_slice(bytes);
        let mut rest = &input[..];
        // Each round takes a message.
        for _ in 0..MOST_PROPOSALS.saturating_add(2) {
            let message = match read_framed(rest, LONGEST) {
                Framed::Message(message, after) => {
                    rest = after;
                    message
                }
                Framed::Part => {
                    self.input = rest.to_vec();
                    return Outcome::Waiting;
                }
                Framed::Bad => break,
            };
            let Some((b'\n', text)) = message.split_last() else {
                break;
            };
            if !self.greeted {
                if text != VERSION {
                    break;
                }
                self.greeted = true;
                if !self.dials {
                    put(out, VERSION);
                }
                continue;
            }
            let step = if self.dials {
                self.answered(text, out)
            } else {
                self.proposed(text, out)
            };
            match step {
                Step::Next => {}
                Step::Agreed(place) => {
                    self.ended = true;
                    return Outcome::Agreed(place, rest.to_vec());
                }
                Step::Failed => break,
            }
        }
        self.ended = true;
        Outcome::Failed
    }

    /// Handles the answer to the last proposal.
    fn answered(&mut self, text: &[u8], out: &mut Vec<u8>) -> Step {
        let place = self.proposals.saturating_sub(1) as usize;
        let Some(protocol) = self.protocols.get(place) else {
            return Step::Failed;
        };
        if text == &protocol[..] {
            return Step::Agreed(place);
        }
        if text != REFUSAL || self.proposals >= MOST_PROPOSALS {
            return Step::Failed;
        }
        match self.protocols.get(place.saturating_add(1)) {
            Some(protocol) => {
                put(out, protocol);
                self.proposals = self.proposals.saturating_add(1);
                Step::Next
            }
            None => Step::Failed,
        }
    }

    /// Handles a proposal.
    fn proposed(&mut self, text: &[u8], out: &mut Vec<u8>) -> Step {
        let mut place = 0usize;
        for protocol in &self.protocols {
            if text == &protocol[..] {
                put(out, protocol);
                return Step::Agreed(place);
            }
            place = place.saturating_add(1);
        }
        put(out, REFUSAL);
        self.proposals = self.proposals.saturating_add(1);
        if self.proposals < MOST_PROPOSALS {
            Step::Next
        } else {
            Step::Failed
        }
    }
}
