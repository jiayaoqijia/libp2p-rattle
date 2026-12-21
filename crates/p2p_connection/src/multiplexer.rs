// The two multiplexers behind one face. What differs is that mplex has no windows, no
// pings and no way to say goodbye.

use mplex::Mplex;
use yamux::{Config, Event, FIRST_WINDOW, Yamux};

pub const YAMUX: &[u8] = b"/yamux/1.0.0";
pub const MPLEX: &[u8] = b"/mplex/6.7.0";

pub enum Multiplexer {
    Yamux(Yamux),
    Mplex(Mplex),
}

/// The other side broke the multiplexer's rules.
pub struct Broken;

/// What an event of mplex would be in yamux.
fn translate(event: mplex::Event) -> Event {
    match event {
        mplex::Event::Opened(id) => Event::Opened(id),
        mplex::Event::Data(id, data) => Event::Data(id, data),
        mplex::Event::Finished(id) => Event::Finished(id),
        mplex::Event::Reset(id) => Event::Reset(id),
    }
}

impl Multiplexer {
    /// The one that both sides have agreed on. A window of yamux is as much as may wait to
    /// be read in mplex.
    pub fn new(protocol: &[u8], dialed: bool, config: Config) -> Multiplexer {
        if protocol == MPLEX {
            Multiplexer::Mplex(Mplex::new(mplex::Config {
                most_unread: config.window.max(FIRST_WINDOW) as usize,
                most_streams: config.most_streams,
            }))
        } else {
            Multiplexer::Yamux(Yamux::new(dialed, config))
        }
    }

    pub fn take_output(&mut self) -> Vec<u8> {
        match self {
            Multiplexer::Yamux(yamux) => yamux.take_output(),
            Multiplexer::Mplex(mplex) => mplex.take_output(),
        }
    }

    pub fn receive(&mut self, bytes: &[u8]) -> Result<Vec<Event>, Broken> {
        match self {
            Multiplexer::Yamux(yamux) => match yamux.receive(bytes) {
                Ok(events) => Ok(events),
                Err(_) => Err(Broken),
            },
            Multiplexer::Mplex(mplex) => match mplex.receive(bytes) {
                Ok(happened) => {
                    let mut events = Vec::new();
                    for event in happened {
                        events.push(translate(event));
                    }
                    Ok(events)
                }
                Err(_) => Err(Broken),
            },
        }
    }

    pub fn open(&mut self) -> Option<u32> {
        match self {
            Multiplexer::Yamux(yamux) => yamux.open(),
            Multiplexer::Mplex(mplex) => mplex.open(),
        }
    }

    pub fn send(&mut self, id: u32, bytes: &[u8]) -> bool {
        match self {
            Multiplexer::Yamux(yamux) => yamux.send(id, bytes),
            Multiplexer::Mplex(mplex) => mplex.send(id, bytes),
        }
    }

    pub fn waiting(&mut self, id: u32) -> usize {
        match self {
            Multiplexer::Yamux(yamux) => yamux.waiting(id),
            Multiplexer::Mplex(mplex) => mplex.waiting(id),
        }
    }

    pub fn consumed(&mut self, id: u32, size: usize) {
        match self {
            Multiplexer::Yamux(yamux) => yamux.consumed(id, size),
            Multiplexer::Mplex(mplex) => mplex.consumed(id, size),
        }
    }

    pub fn finish(&mut self, id: u32) {
        match self {
            Multiplexer::Yamux(yamux) => yamux.finish(id),
            Multiplexer::Mplex(mplex) => mplex.finish(id),
        }
    }

    pub fn reset(&mut self, id: u32) {
        match self {
            Multiplexer::Yamux(yamux) => yamux.reset(id),
            Multiplexer::Mplex(mplex) => mplex.reset(id),
        }
    }

    pub fn go_away(&mut self, reason: u32) {
        match self {
            Multiplexer::Yamux(yamux) => yamux.go_away(reason),
            Multiplexer::Mplex(_) => {}
        }
    }
}
