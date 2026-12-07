//! FLV muxing helpers. The byte layout is identical to the Go `internal/hub/flv.go`.

use super::Frame;

const FLV_HEADER: [u8; 13] = [
    b'F', b'L', b'V', 0x01, 0x05, 0x00, 0x00, 0x00, 0x09, 0x00, 0x00, 0x00, 0x00,
];

pub fn flv_header() -> Vec<u8> {
    FLV_HEADER.to_vec()
}

/// Encodes a single FLV tag: 11-byte tag header, payload, 4-byte PreviousTagSize.
pub fn flv_tag(frame: &Frame) -> Vec<u8> {
    let size = frame.data.len() as u32;
    let mut out = Vec::with_capacity(11 + frame.data.len() + 4);

    out.push(frame.kind);

    out.push((size >> 16) as u8);
    out.push((size >> 8) as u8);
    out.push(size as u8);

    out.push((frame.timestamp >> 16) as u8);
    out.push((frame.timestamp >> 8) as u8);
    out.push(frame.timestamp as u8);
    out.push((frame.timestamp >> 24) as u8);

    out.extend_from_slice(&[0, 0, 0]); // stream id
    out.extend_from_slice(&frame.data);

    out.extend_from_slice(&(11 + size).to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;

    use super::*;

    #[test]
    fn writes_go_compatible_header() {
        assert_eq!(
            flv_header(),
            vec![b'F', b'L', b'V', 0x01, 0x05, 0x00, 0x00, 0x00, 0x09, 0x00, 0x00, 0x00, 0x00]
        );
    }

    #[test]
    fn writes_tag_header_and_previous_size() {
        let frame = Frame {
            timestamp: 0x0102_0304,
            kind: 9,
            data: Bytes::from_static(&[0x17, 0x01, 0xAA, 0xBB]),
        };

        let tag = flv_tag(&frame);
        assert_eq!(tag.len(), 11 + 4 + 4);
        assert_eq!(tag[0], 9);
        assert_eq!(&tag[1..4], &[0, 0, 4]);
        assert_eq!(&tag[4..8], &[0x02, 0x03, 0x04, 0x01]);
        assert_eq!(&tag[8..11], &[0, 0, 0]);
        assert_eq!(&tag[11..15], &[0x17, 0x01, 0xAA, 0xBB]);
        assert_eq!(&tag[15..19], &15u32.to_be_bytes());
    }
}
