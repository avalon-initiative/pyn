//! Reads what a TLS client puts in its ClientHello: one connection is accepted, read and dropped.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

pub const X25519MLKEM768: u16 = 0x11ec;
pub const X25519: u16 = 0x001d;
pub const SECP256R1: u16 = 0x0017;
pub const SECP384R1: u16 = 0x0018;

/// What the client says before TLS starts.
#[derive(Debug, Clone, Copy)]
pub enum Before {
    Nothing,
    PostgresSslRequest,
    SmtpStartTls,
}

/// The key exchange groups a ClientHello lists and those it sends key shares for, in its order.
#[derive(Debug)]
pub struct Offer {
    pub groups: Vec<u16>,
    pub shares: Vec<u16>,
}

pub struct HelloServer {
    pub port: u16,
    offer: Receiver<std::io::Result<Offer>>,
}

impl HelloServer {
    pub fn start(before: Before) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (send, offer) = channel();
        std::thread::spawn(move || {
            let read = listener.accept().and_then(|(sock, _)| serve(sock, before));
            let _ = send.send(read);
        });
        Self { port, offer }
    }

    /// Panics unless the client offered the hybrid group first and kept the classical ones. Call after the client failed.
    pub fn assert_hybrid_first(self) {
        let offer = self
            .offer
            .recv_timeout(Duration::from_secs(10))
            .expect("no client connected")
            .expect("no ClientHello");
        assert_eq!(
            offer.groups,
            [X25519MLKEM768, SECP384R1, X25519, SECP256R1],
            "supported_groups"
        );
        assert_eq!(offer.shares, [X25519MLKEM768, X25519], "key_share");
    }
}

fn serve(mut sock: TcpStream, before: Before) -> std::io::Result<Offer> {
    sock.set_read_timeout(Some(Duration::from_secs(10)))?;
    match before {
        Before::Nothing => {}
        Before::PostgresSslRequest => {
            sock.read_exact(&mut [0; 8])?;
            sock.write_all(b"S")?;
        }
        Before::SmtpStartTls => {
            let mut lines = BufReader::new(sock.try_clone()?);
            sock.write_all(b"220 test ESMTP\r\n")?;
            lines.read_line(&mut String::new())?;
            sock.write_all(b"250-test\r\n250 STARTTLS\r\n")?;
            lines.read_line(&mut String::new())?;
            sock.write_all(b"220 go ahead\r\n")?;
        }
    }
    let mut message = Vec::new();
    // A handshake message may span records: 1 type byte and 3 length bytes, then the body.
    while message.len() < 4
        || message.len() < 4 + u32::from_be_bytes([0, message[1], message[2], message[3]]) as usize
    {
        let mut header = [0; 5];
        sock.read_exact(&mut header)?;
        assert_eq!(header[0], 22, "not a TLS handshake record");
        let mut body = vec![0; usize::from(u16::from_be_bytes([header[3], header[4]]))];
        sock.read_exact(&mut body)?;
        message.extend(body);
    }
    Ok(parse(&message))
}

fn take<'a>(rest: &mut &'a [u8], n: usize) -> &'a [u8] {
    let (head, tail) = rest.split_at(n);
    *rest = tail;
    head
}

fn int(rest: &mut &[u8], bytes: usize) -> usize {
    take(rest, bytes)
        .iter()
        .fold(0, |n, b| n << 8 | usize::from(*b))
}

fn parse(message: &[u8]) -> Offer {
    let mut rest = message;
    assert_eq!(int(&mut rest, 1), 1, "not a ClientHello");
    take(&mut rest, 3 + 2 + 32);
    for length_bytes in [1, 2, 1] {
        let n = int(&mut rest, length_bytes);
        take(&mut rest, n);
    }
    let mut offer = Offer {
        groups: Vec::new(),
        shares: Vec::new(),
    };
    let n = int(&mut rest, 2);
    let mut extensions = take(&mut rest, n);
    while !extensions.is_empty() {
        let kind = int(&mut extensions, 2);
        let n = int(&mut extensions, 2);
        let mut data = take(&mut extensions, n);
        match kind {
            10 => {
                take(&mut data, 2);
                while !data.is_empty() {
                    offer.groups.push(int(&mut data, 2) as u16);
                }
            }
            51 => {
                take(&mut data, 2);
                while !data.is_empty() {
                    offer.shares.push(int(&mut data, 2) as u16);
                    let n = int(&mut data, 2);
                    take(&mut data, n);
                }
            }
            _ => {}
        }
    }
    offer
}
