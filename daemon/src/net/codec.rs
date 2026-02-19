use bytes::{Buf, BufMut, BytesMut};
use tokio_util::codec::{Decoder, Encoder};

use super::protocol::WireMessage;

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

        if length > 10 * 1024 * 1024 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("Frame too large: {} bytes", length),
            ));
        }

        if src.len() < 4 + length {
            src.reserve(4 + length - src.len());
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

        dst.put_u32(data.len() as u32);
        dst.extend_from_slice(&data);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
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
        let msg = roundtrip(WireMessage::ClipboardUpdate {
            content: "hello".into(),
        });
        match msg {
            WireMessage::ClipboardUpdate { content } => assert_eq!(content, "hello"),
            _ => panic!("expected ClipboardUpdate"),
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
        // 11 MB length prefix
        let len = 11 * 1024 * 1024u32;
        let mut buf = BytesMut::new();
        buf.put_u32(len);
        assert!(codec.decode(&mut buf).is_err());
    }
}
