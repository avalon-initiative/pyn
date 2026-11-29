//! The packed transfer format (decision #1545): many objects in one streamed, zstd-compressed body.
//!
//! A pack is `PYNPACK` and a version byte, then one zstd stream of frames: a kind byte, a 32-byte id, a little-endian
//! `u32` length and the body. A zero kind byte ends the pack. Every frame's id is checked against its body while it is
//! read, so a reader never hands out an object that does not hash to its id.

#![warn(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap
)]

use std::io::{self, BufReader, Read, Write};

use pyn_object::{Kind, ObjectId, hash_object_sha256};
use sha2::{Digest, Sha256};

pub const MAGIC: &[u8; 7] = b"PYNPACK";
pub const VERSION: u8 = 1;
/// The media type of a pack body.
pub const CONTENT_TYPE: &str = "application/x-pyn-pack";
const LEVEL: i32 = 3;
const END: u8 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameKind {
    /// A git commit body; the id is its SHA-256 git id.
    Commit,
    /// A git tree body; the id is its SHA-256 git id.
    Tree,
    /// A whole file; the id is its SHA-256 git blob id.
    Blob,
    /// A piece of a large file; the id is the raw SHA-256 of its bytes.
    Chunk,
    /// The ordered raw SHA-256 digests of a large file's chunks; the id is the blob id they must assemble to.
    Assemble,
    /// JSON the route defines (for a download, the branch heads); the id is the raw SHA-256 of the body.
    Meta,
}

impl FrameKind {
    fn byte(self) -> u8 {
        match self {
            Self::Commit => 1,
            Self::Tree => 2,
            Self::Blob => 3,
            Self::Chunk => 4,
            Self::Assemble => 5,
            Self::Meta => 6,
        }
    }

    fn from_byte(b: u8) -> Option<Self> {
        Some(match b {
            1 => Self::Commit,
            2 => Self::Tree,
            3 => Self::Blob,
            4 => Self::Chunk,
            5 => Self::Assemble,
            6 => Self::Meta,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Commit => "commit",
            Self::Tree => "tree",
            Self::Blob => "blob",
            Self::Chunk => "chunk",
            Self::Assemble => "assemble",
            Self::Meta => "meta",
        }
    }

    fn git_kind(self) -> Option<Kind> {
        match self {
            Self::Commit => Some(Kind::Commit),
            Self::Tree => Some(Kind::Tree),
            Self::Blob => Some(Kind::Blob),
            _ => None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("reading the pack: {0}")]
    Io(#[from] io::Error),
    #[error("the body is not a pyn pack")]
    NotAPack,
    #[error("pack version {0} is not supported")]
    Version(u8),
    #[error("unknown frame kind {0}")]
    UnknownKind(u8),
    #[error("a {kind} frame of {len} bytes is over the limit of {max}")]
    TooLarge {
        kind: &'static str,
        len: u64,
        max: u64,
    },
    #[error("{kind} {id} does not match its content")]
    Mismatch { kind: &'static str, id: String },
    #[error("the pack ends before its end marker")]
    Truncated,
    #[error("the pack is malformed: {0}")]
    Malformed(String),
}

/// One object read from a pack, already checked against its id (an `Assemble` frame only for its shape).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub kind: FrameKind,
    pub id: [u8; 32],
    pub body: Vec<u8>,
}

impl Frame {
    /// The id as a SHA-256 object id.
    pub fn object_id(&self) -> ObjectId {
        ObjectId::sha256(self.id)
    }

    /// The chunk digests of an `Assemble` frame.
    pub fn chunks(&self) -> impl Iterator<Item = ObjectId> + '_ {
        self.body
            .as_chunks::<32>()
            .0
            .iter()
            .map(|d| ObjectId::sha256(*d))
    }
}

/// The id a frame of `kind` with `body` must carry; `None` for `Assemble`, whose id depends on the chunks' bytes.
pub fn id_of(kind: FrameKind, body: &[u8]) -> Option<[u8; 32]> {
    match kind.git_kind() {
        Some(git) => Some(hash_object_sha256(git, body)),
        None if kind == FrameKind::Assemble => None,
        None => Some(Sha256::digest(body).into()),
    }
}

/// Writes frames into a zstd stream; `finish` adds the end marker.
pub struct PackWriter<W: Write> {
    enc: zstd::Encoder<'static, W>,
}

impl<W: Write> PackWriter<W> {
    pub fn new(mut out: W) -> io::Result<Self> {
        out.write_all(MAGIC)?;
        out.write_all(&[VERSION])?;
        Ok(Self {
            enc: zstd::Encoder::new(out, LEVEL)?,
        })
    }

    /// Appends a frame whose id is computed from its body (every kind but `Assemble`).
    pub fn object(&mut self, kind: FrameKind, body: &[u8]) -> io::Result<[u8; 32]> {
        let id = id_of(kind, body).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "an assemble frame names its id",
            )
        })?;
        self.frame(kind, &id, body)?;
        Ok(id)
    }

    /// Appends an `Assemble` frame: the blob id and its chunks' digests in order.
    pub fn assemble(&mut self, id: &ObjectId, chunks: &[ObjectId]) -> io::Result<()> {
        let body: Vec<u8> = chunks.iter().flat_map(|c| c.as_bytes().to_vec()).collect();
        let raw: [u8; 32] = id
            .as_bytes()
            .try_into()
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "not a SHA-256 id"))?;
        self.frame(FrameKind::Assemble, &raw, &body)
    }

    fn frame(&mut self, kind: FrameKind, id: &[u8; 32], body: &[u8]) -> io::Result<()> {
        let len = u32::try_from(body.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "a frame over 4 GiB"))?;
        self.enc.write_all(&[kind.byte()])?;
        self.enc.write_all(id)?;
        self.enc.write_all(&len.to_le_bytes())?;
        self.enc.write_all(body)
    }

    /// Flushes what is buffered so a streaming reader sees the frames written so far.
    pub fn flush(&mut self) -> io::Result<()> {
        self.enc.flush()
    }

    pub fn finish(mut self) -> io::Result<W> {
        self.enc.write_all(&[END])?;
        self.enc.finish()
    }
}

/// Reads and verifies frames one at a time, holding at most one frame's body.
pub struct PackReader<R: Read> {
    dec: zstd::Decoder<'static, BufReader<R>>,
    max_frame: u64,
    done: bool,
}

impl<R: Read> PackReader<R> {
    /// Checks the header; a frame body over `max_frame` bytes is refused before it is read.
    pub fn new(mut input: R, max_frame: u64) -> Result<Self, Error> {
        let mut head = [0u8; 8];
        input.read_exact(&mut head).map_err(|e| match e.kind() {
            io::ErrorKind::UnexpectedEof => Error::NotAPack,
            _ => Error::Io(e),
        })?;
        if &head[..7] != MAGIC {
            return Err(Error::NotAPack);
        }
        if head[7] != VERSION {
            return Err(Error::Version(head[7]));
        }
        Ok(Self {
            dec: zstd::Decoder::new(input)?,
            max_frame,
            done: false,
        })
    }

    fn fill(&mut self, buf: &mut [u8]) -> Result<(), Error> {
        self.dec.read_exact(buf).map_err(|e| match e.kind() {
            io::ErrorKind::UnexpectedEof => Error::Truncated,
            _ => Error::Io(e),
        })
    }

    /// The next frame, or `None` after the end marker; anything after the marker is refused.
    pub fn next_frame(&mut self) -> Result<Option<Frame>, Error> {
        if self.done {
            return Ok(None);
        }
        let mut kind = [0u8; 1];
        self.fill(&mut kind)?;
        if kind[0] == END {
            self.done = true;
            let mut rest = [0u8; 1];
            return match self.dec.read(&mut rest)? {
                0 => Ok(None),
                _ => Err(Error::Malformed("data after the end marker".into())),
            };
        }
        let kind = FrameKind::from_byte(kind[0]).ok_or(Error::UnknownKind(kind[0]))?;
        let mut id = [0u8; 32];
        self.fill(&mut id)?;
        let mut len = [0u8; 4];
        self.fill(&mut len)?;
        let len = u32::from_le_bytes(len);
        let too_large = Error::TooLarge {
            kind: kind.name(),
            len: u64::from(len),
            max: self.max_frame,
        };
        if u64::from(len) > self.max_frame {
            return Err(too_large);
        }
        let mut body = vec![0u8; usize::try_from(len).map_err(|_| too_large)?];
        self.fill(&mut body)?;
        match id_of(kind, &body) {
            Some(want) if want != id => {
                return Err(Error::Mismatch {
                    kind: kind.name(),
                    id: hex(&id),
                });
            }
            None if body.is_empty() || !body.len().is_multiple_of(32) => {
                return Err(Error::Malformed(
                    "an assemble frame needs one or more 32-byte digests".into(),
                ));
            }
            _ => {}
        }
        Ok(Some(Frame { kind, id, body }))
    }
}

impl<R: Read> Iterator for PackReader<R> {
    type Item = Result<Frame, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_frame().transpose()
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pyn_object::{Algorithm, hash_object};

    fn pack(build: impl FnOnce(&mut PackWriter<Vec<u8>>)) -> Vec<u8> {
        let mut w = PackWriter::new(Vec::new()).unwrap();
        build(&mut w);
        w.finish().unwrap()
    }

    fn read_all(bytes: &[u8], max: u64) -> Result<Vec<Frame>, Error> {
        PackReader::new(bytes, max)?.collect()
    }

    #[test]
    fn frames_round_trip_with_their_ids() {
        let blob = hash_object(Algorithm::Sha256, Kind::Blob, b"hello\n").unwrap();
        let bytes = pack(|w| {
            assert_eq!(
                w.object(FrameKind::Blob, b"hello\n").unwrap(),
                blob.as_bytes()
            );
            w.object(FrameKind::Chunk, &[7u8; 1000]).unwrap();
            let chunk =
                ObjectId::from_bytes(Algorithm::Sha256, &Sha256::digest([7u8; 1000])).unwrap();
            w.assemble(&blob, &[chunk, chunk]).unwrap();
            w.object(FrameKind::Meta, b"{}").unwrap();
        });
        let frames = read_all(&bytes, 1 << 20).unwrap();
        let kinds: Vec<_> = frames.iter().map(|f| f.kind).collect();
        assert_eq!(
            kinds,
            [
                FrameKind::Blob,
                FrameKind::Chunk,
                FrameKind::Assemble,
                FrameKind::Meta
            ]
        );
        assert_eq!(frames[0].object_id(), blob);
        assert_eq!(frames[0].body, b"hello\n");
        assert_eq!(frames[2].chunks().count(), 2);
    }

    #[test]
    fn an_empty_pack_has_no_frames() {
        assert!(read_all(&pack(|_| {}), 1).unwrap().is_empty());
    }

    #[test]
    fn a_body_that_does_not_hash_to_its_id_is_refused() {
        let mut w = PackWriter::new(Vec::new()).unwrap();
        let id = id_of(FrameKind::Blob, b"one").unwrap();
        w.frame(FrameKind::Blob, &id, b"two").unwrap();
        let err = read_all(&w.finish().unwrap(), 100).unwrap_err();
        assert!(matches!(err, Error::Mismatch { kind: "blob", .. }), "{err}");
    }

    #[test]
    fn a_frame_over_the_limit_is_refused_before_its_body_is_read() {
        let bytes = pack(|w| {
            w.object(FrameKind::Blob, &[1u8; 200]).unwrap();
        });
        assert!(matches!(
            read_all(&bytes, 100).unwrap_err(),
            Error::TooLarge { len: 200, .. }
        ));
    }

    #[test]
    fn a_pack_cut_short_or_with_a_bad_header_is_refused() {
        let bytes = pack(|w| {
            w.object(FrameKind::Tree, b"").unwrap();
        });
        let mut w = PackWriter::new(Vec::new()).unwrap();
        w.object(FrameKind::Tree, b"").unwrap();
        let unfinished = w.enc.finish().unwrap();
        assert!(matches!(
            read_all(&unfinished, 10).unwrap_err(),
            Error::Truncated
        ));
        assert!(matches!(
            read_all(b"PYNPAC", 10).unwrap_err(),
            Error::NotAPack
        ));
        let mut newer = bytes.clone();
        newer[7] = 9;
        assert!(matches!(
            read_all(&newer, 10).unwrap_err(),
            Error::Version(9)
        ));
        assert!(matches!(
            read_all(b"GARBAGE!xx", 10).unwrap_err(),
            Error::NotAPack
        ));
    }

    #[test]
    fn an_assemble_frame_needs_whole_digests_and_an_unknown_kind_is_refused() {
        let mut w = PackWriter::new(Vec::new()).unwrap();
        w.frame(FrameKind::Assemble, &[0; 32], &[1; 31]).unwrap();
        assert!(matches!(
            read_all(&w.finish().unwrap(), 100).unwrap_err(),
            Error::Malformed(_)
        ));
        let mut w = PackWriter::new(Vec::new()).unwrap();
        w.enc.write_all(&[42]).unwrap();
        assert!(matches!(
            read_all(&w.finish().unwrap(), 100).unwrap_err(),
            Error::UnknownKind(42)
        ));
    }

    #[test]
    fn data_after_the_end_marker_is_refused() {
        let mut w = PackWriter::new(Vec::new()).unwrap();
        w.enc.write_all(&[END, 1]).unwrap();
        let bytes = w.enc.finish().unwrap();
        assert!(matches!(
            read_all(&bytes, 100).unwrap_err(),
            Error::Malformed(_)
        ));
    }
}
