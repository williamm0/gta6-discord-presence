//! Discord's frames: int32 opcode, int32 length (little-endian), then that many bytes of JSON.

pub const HANDSHAKE: u32 = 0;
pub const FRAME: u32 = 1;
pub const CLOSE: u32 = 2;
pub const PING: u32 = 3;
pub const PONG: u32 = 4;

const MAX_LENGTH: usize = 1 << 20;

pub fn build(op: u32, body: &[u8]) -> Vec<u8> {
    let length = u32::try_from(body.len()).unwrap_or(u32::MAX);
    [&op.to_le_bytes()[..], &length.to_le_bytes()[..], body].concat()
}

/// Puts frames together from however the bytes arrive.
#[derive(Default)]
pub struct Reader {
    bytes: Vec<u8>,
}

impl Reader {
    pub fn push(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    /// The next whole frame, None when more bytes are needed, or the length that can't be right.
    pub fn next(&mut self) -> Result<Option<(u32, Vec<u8>)>, u32> {
        let Some((&[o0, o1, o2, o3, l0, l1, l2, l3], rest)) = self.bytes.split_first_chunk() else {
            return Ok(None);
        };
        let length = u32::from_le_bytes([l0, l1, l2, l3]);
        let size = length as usize;
        if size > MAX_LENGTH {
            return Err(length);
        }
        let Some(body) = rest.get(..size) else {
            return Ok(None);
        };
        let body = body.to_vec();
        self.bytes.drain(..8 + size);
        Ok(Some((u32::from_le_bytes([o0, o1, o2, o3]), body)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout() {
        assert_eq!(build(1, b"{}"), [1, 0, 0, 0, 2, 0, 0, 0, b'{', b'}']);
    }

    #[test]
    fn one_byte_at_a_time() {
        let mut r = Reader::default();
        let sent = [build(FRAME, b"hello"), build(PING, b""), build(CLOSE, b"x")].concat();
        let mut got = vec![];
        for b in sent {
            r.push(&[b]);
            while let Some(f) = r.next().unwrap() {
                got.push(f);
            }
        }
        assert_eq!(got, [(FRAME, b"hello".to_vec()), (PING, vec![]), (CLOSE, b"x".to_vec())]);
        assert!(r.bytes.is_empty());
    }

    #[test]
    fn several_at_once_and_a_part() {
        let mut r = Reader::default();
        r.push(&[build(FRAME, b"a"), build(FRAME, b"b")].concat());
        r.push(&build(FRAME, b"cde")[..9]);
        assert_eq!(r.next(), Ok(Some((FRAME, b"a".to_vec()))));
        assert_eq!(r.next(), Ok(Some((FRAME, b"b".to_vec()))));
        assert_eq!(r.next(), Ok(None));
        r.push(b"de");
        assert_eq!(r.next(), Ok(Some((FRAME, b"cde".to_vec()))));
        assert_eq!(r.next(), Ok(None));
    }

    #[test]
    fn oversized() {
        for length in [MAX_LENGTH as u32 + 1, i32::MAX as u32, u32::MAX] {
            let mut r = Reader::default();
            r.push(&[&1u32.to_le_bytes()[..], &length.to_le_bytes()[..]].concat());
            assert_eq!(r.next(), Err(length));
        }
        let mut r = Reader::default();
        r.push(&build(FRAME, &vec![b'x'; MAX_LENGTH]));
        assert_eq!(r.next().unwrap().unwrap().1.len(), MAX_LENGTH);
    }
}
