use bytes::{Buf, BufMut, BytesMut};
use tokio_util::codec::{Decoder, Encoder};

use super::protocol::WireMessage;

/// Largest single wire frame, in bytes. Payloads that could exceed this are
/// chunked at the protocol layer (see `protocol::clipboard_messages`), so
/// hitting this limit means something is malformed rather than merely large.
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// Most a decoder reserves ahead of bytes it has actually received.
const RESERVE_STEP: usize = 64 * 1024;

/// Length-prefixed bincode codec for wire protocol messages.
/// Format: [4-byte big-endian length][bincode payload]
#[derive(Debug)]
pub struct MessageCodec;

impl Decoder for MessageCodec {
    type Item = WireMessage;
    type Error = std::io::Error;

    fn decode(&mut self, src: &mut BytesMut) -> Result<Option<Self::Item>, Self::Error> {
        if src.len() < 4 {
            return Ok(None);
        }

        let length = u32::from_be_bytes([src[0], src[1], src[2], src[3]]) as usize;

        if length > MAX_FRAME_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("Frame too large: {} bytes", length),
            ));
        }

        if src.len() < 4 + length {
            // Grow toward the frame in bounded steps as bytes actually arrive:
            // reserving the declared length up front let any connection — even
            // one that never sends the rest — pin 16 MB (plan M5).
            src.reserve((4 + length - src.len()).min(RESERVE_STEP));
            return Ok(None);
        }

        src.advance(4);
        let data = src.split_to(length);

        let message: WireMessage = bincode::deserialize(&data).map_err(|e| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string())
        })?;

        Ok(Some(message))
    }
}

impl Encoder<WireMessage> for MessageCodec {
    type Error = std::io::Error;

    fn encode(&mut self, item: WireMessage, dst: &mut BytesMut) -> Result<(), Self::Error> {
        let data = bincode::serialize(&item).map_err(|e| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string())
        })?;

        // Refuse to emit a frame the peer is required to reject. The peer's
        // decoder treats an oversized frame as a fatal stream error and drops
        // the connection, so sending one would turn "clipboard too big" into
        // "peer disconnected".
        if data.len() > MAX_FRAME_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("Refusing to send oversized frame: {} bytes", data.len()),
            ));
        }

        dst.put_u32(data.len() as u32);
        dst.extend_from_slice(&data);
        Ok(())
    }
}

#[cfg(test)]
mod tests {

    /// Attack (M5): a 16 MB length prefix followed by nothing must not make
    /// the decoder reserve 16 MB.
    #[test]
    fn a_giant_length_prefix_reserves_only_a_bounded_step() {
        let mut codec = MessageCodec;
        let mut buf = BytesMut::new();
        buf.extend_from_slice(&((MAX_FRAME_BYTES as u32).to_be_bytes()));
        buf.extend_from_slice(&[0u8; 8]);
        assert!(codec.decode(&mut buf).unwrap().is_none());
        assert!(buf.capacity() <= 2 * RESERVE_STEP, "reserved {} bytes ahead of data", buf.capacity());
    }

    use super::*;

    fn roundtrip(msg: WireMessage) -> WireMessage {
        let mut codec = MessageCodec;
        let mut buf = BytesMut::new();
        codec.encode(msg, &mut buf).unwrap();
        codec.decode(&mut buf).unwrap().unwrap()
    }

    #[test]
    fn roundtrip_ping() {
        let msg = roundtrip(WireMessage::Ping(42));
        match msg {
            WireMessage::Ping(v) => assert_eq!(v, 42),
            _ => panic!("expected Ping"),
        }
    }

    #[test]
    fn roundtrip_focus_leave() {
        let msg = roundtrip(WireMessage::FocusLeave);
        assert!(matches!(msg, WireMessage::FocusLeave));
    }

    #[test]
    fn roundtrip_clipboard_update() {
        use super::super::protocol::ClipboardContent;
        let msg = roundtrip(WireMessage::ClipboardUpdate {
            content: ClipboardContent::Text("hello".into()),
        });
        match msg {
            WireMessage::ClipboardUpdate { content: ClipboardContent::Text(t) } => assert_eq!(t, "hello"),
            _ => panic!("expected ClipboardUpdate with Text"),
        }
    }

    #[test]
    fn incomplete_frame_returns_none() {
        let mut codec = MessageCodec;
        let mut buf = BytesMut::from(&[0u8, 0, 0, 10][..]); // says 10 bytes but none present
        assert!(codec.decode(&mut buf).unwrap().is_none());
    }

    #[test]
    fn too_short_for_header_returns_none() {
        let mut codec = MessageCodec;
        let mut buf = BytesMut::from(&[0u8, 0][..]);
        assert!(codec.decode(&mut buf).unwrap().is_none());
    }

    #[test]
    fn oversized_frame_returns_error() {
        let mut codec = MessageCodec;
        // 17 MB length prefix (over 16 MB limit)
        let len = 17 * 1024 * 1024u32;
        let mut buf = BytesMut::new();
        buf.put_u32(len);
        assert!(codec.decode(&mut buf).is_err());
    }

    #[test]
    fn zero_length_frame_returns_deserialization_error() {
        let mut codec = MessageCodec;
        let mut buf = BytesMut::new();
        buf.put_u32(0); // zero-length payload
        // bincode can't deserialize WireMessage from empty bytes
        let result = codec.decode(&mut buf);
        assert!(result.is_err());
    }

    #[test]
    fn exactly_16mb_is_accepted() {
        let mut codec = MessageCodec;
        let len = 16 * 1024 * 1024u32;
        let mut buf = BytesMut::new();
        buf.put_u32(len);
        // Not enough data yet — should return None, not error
        let result = codec.decode(&mut buf);
        assert!(result.unwrap().is_none());
    }

    #[test]
    fn corrupted_payload_returns_error() {
        let mut codec = MessageCodec;
        let mut buf = BytesMut::new();
        buf.put_u32(4); // 4-byte payload
        buf.extend_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]); // garbage bincode
        let result = codec.decode(&mut buf);
        assert!(result.is_err());
    }

    #[test]
    fn encode_produces_length_prefix() {
        let mut codec = MessageCodec;
        let mut buf = BytesMut::new();
        codec.encode(WireMessage::Ping(1), &mut buf).unwrap();
        // First 4 bytes are the length prefix
        let len = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
        assert_eq!(buf.len(), 4 + len);
    }

    #[test]
    fn multiple_messages_in_buffer() {
        let mut codec = MessageCodec;
        let mut buf = BytesMut::new();
        codec.encode(WireMessage::Ping(1), &mut buf).unwrap();
        codec.encode(WireMessage::Pong(2), &mut buf).unwrap();

        let msg1 = codec.decode(&mut buf).unwrap().unwrap();
        assert!(matches!(msg1, WireMessage::Ping(1)));

        let msg2 = codec.decode(&mut buf).unwrap().unwrap();
        assert!(matches!(msg2, WireMessage::Pong(2)));

        // Buffer should now be empty
        assert!(codec.decode(&mut buf).unwrap().is_none());
    }
}
