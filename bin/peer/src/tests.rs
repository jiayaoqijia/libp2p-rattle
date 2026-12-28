// The program's small tests. They are apart from the code, because all of that is proved
// never to panic, and a test that fails has to.

use crate::link::{Link, News};
use noise::Entropy;
use p2p_address::{Multiaddr, SecretKey};
use std::io::Read;
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

const LONG: Duration = Duration::from_secs(60);

fn sockets() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let first = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    (first, listener.accept().unwrap().0)
}

fn link(socket: TcpStream, dialed: bool, seed: u8) -> Link {
    let key = SecretKey::new(&[seed; 32], &[9; 32]).unwrap();
    let entropy = Entropy {
        secret: [seed + 10; 32],
        ephemeral: [seed + 20; 32],
        mask: [seed + 30; 32],
    };
    let address = Multiaddr::from_text("/ip4/127.0.0.1/tcp/9000").unwrap();
    Link::new(socket, &key, &entropy, dialed, address, b"test").unwrap()
}

/// A socket takes much of the output in many parts. All of it arrives in order, and what is
/// left is moved less often than it is sent.
#[test]
fn a_slow_socket() {
    let (socket, mut other) = sockets();
    let mut link = link(socket, true, 1);
    let text: Vec<u8> = (0..20_000_000u32).map(|i| (i % 251) as u8).collect();
    link.output = text.clone();
    other.set_nonblocking(true).unwrap();
    let mut buffer = vec![0; 100_000];
    let (mut got, mut moved) = (Vec::new(), 0);
    let start = Instant::now();
    while got.len() < text.len() || !link.output.is_empty() {
        let place = link.output.as_ptr();
        link.write();
        // The first round appends the start of the handshake.
        if link.output.as_ptr() != place && !got.is_empty() {
            moved += link.output.len();
        }
        if let Ok(size) = other.read(&mut buffer) {
            got.extend_from_slice(&buffer[..size]);
        }
        assert!(link.error.is_none() && start.elapsed() < LONG);
    }
    assert!(got[..text.len()] == text);
    assert!(moved <= text.len(), "{moved}");
}

/// The start of a long RPC stays where it is while the rest comes in small parts.
#[test]
fn a_long_rpc() {
    let (first, second) = sockets();
    let mut links = [link(first, true, 1), link(second, false, 2)];
    let rpcs = [vec![1; 3_000_000], vec![2; 5], vec![3; 1_000_000]];
    let mut buffer = vec![0; 1000];
    let (mut ready, mut got) = (0, Vec::new());
    let (mut moves, mut reads) = (0, 0);
    let start = Instant::now();
    while got.len() < rpcs.len() {
        for side in 0..2 {
            let long = |link: &Link| {
                let mut inputs = link.streams.iter().map(|stream| &stream.input);
                let long = inputs.rfind(|input| input.len() > 100_000);
                long.map(|input| (input.as_ptr(), input.len()))
            };
            let before = long(&links[side]);
            for news in links[side].read(&mut buffer) {
                match news {
                    News::Gossips(_) => ready += 1,
                    News::Rpc(rpc) => got.push(rpc),
                    _ => {}
                }
            }
            if let (Some((place, size)), Some((after, more))) = (before, long(&links[side])) {
                reads += (more > size) as usize;
                moves += (after != place) as usize;
            }
            links[side].write();
            assert!(links[side].error.is_none() && start.elapsed() < LONG);
        }
        if ready == 2 {
            for rpc in &rpcs {
                links[0].send_rpc(rpc);
            }
            ready = 0;
        }
    }
    assert!(got == rpcs);
    assert!(reads > 30 && moves < 10, "{reads} {moves}");
}
