//! Tiny helper the browser extension talks to (browser "native messaging").
//! Protocol: each message is a 4-byte little-endian length followed by JSON.
//!
//! TODO(extension): forward `add` requests to the running app (start it if needed) and
//! reply with `{"ok": true}`. For now it answers that nothing is wired up so the
//! extension falls back to the browser's own download.

use std::io::{self, Read, Write};

const MAX_MESSAGE: usize = 1 << 20;

fn read_message<R: Read>(r: &mut R) -> io::Result<Option<Vec<u8>>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let n = u32::from_le_bytes(len) as usize;
    if n > MAX_MESSAGE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "message too large",
        ));
    }
    let mut buf = vec![0u8; n];
    r.read_exact(&mut buf)?;
    Ok(Some(buf))
}

fn write_message<W: Write>(w: &mut W, body: &[u8]) -> io::Result<()> {
    w.write_all(&(body.len() as u32).to_le_bytes())?;
    w.write_all(body)?;
    w.flush()
}

fn main() -> io::Result<()> {
    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    while let Some(_msg) = read_message(&mut stdin)? {
        write_message(&mut stdout, br#"{"ok":false,"reason":"app-not-connected"}"#)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn messages_round_trip() {
        let mut out = Vec::new();
        write_message(&mut out, b"{\"a\":1}").unwrap();
        let got = read_message(&mut Cursor::new(out)).unwrap().unwrap();
        assert_eq!(got, b"{\"a\":1}");
    }

    #[test]
    fn oversized_messages_are_rejected() {
        let mut data = ((MAX_MESSAGE as u32) + 1).to_le_bytes().to_vec();
        data.extend_from_slice(b"x");
        assert!(read_message(&mut Cursor::new(data)).is_err());
    }
}
