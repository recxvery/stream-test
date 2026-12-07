package hub

import (
	"encoding/binary"
	"io"
)

func WriteFLVHeader(w io.Writer) error {
	header := []byte{'F', 'L', 'V', 0x01, 0x05, 0x00, 0x00, 0x00, 0x09, 0x00, 0x00, 0x00, 0x00}
	_, err := w.Write(header)
	return err
}

func WriteFLVTag(w io.Writer, f Frame) error {
	// TagHeader: type(1) + datasize(3) + timestamp(3) + timestamp_ext(1) + streamid(3) = 11
	header := make([]byte, 11)
	header[0] = f.Type

	size := uint32(len(f.Data))
	header[1] = byte(size >> 16)
	header[2] = byte(size >> 8)
	header[3] = byte(size)

	ts := f.Timestamp
	header[4] = byte(ts >> 16)
	header[5] = byte(ts >> 8)
	header[6] = byte(ts)
	header[7] = byte(ts >> 24)

	// stream id = 0
	if _, err := w.Write(header); err != nil {
		return err
	}
	if _, err := w.Write(f.Data); err != nil {
		return err
	}

	// PreviousTagSize
	prev := make([]byte, 4)
	binary.BigEndian.PutUint32(prev, 11+size)
	_, err := w.Write(prev)
	return err
}
