package rtmp

import (
	"net"
	"sync"
	"time"
)

type deadlineConn struct {
	net.Conn
	onClose func()
	once    sync.Once
	timeout time.Duration
}

func (c *deadlineConn) Read(b []byte) (int, error) {
	if c.timeout > 0 {
		_ = c.SetReadDeadline(time.Now().Add(c.timeout))
	}

	return c.Conn.Read(b)
}

func (c *deadlineConn) Close() error {
	c.once.Do(func() {
		if c.onClose != nil {
			c.onClose()
		}
	})

	return c.Conn.Close()
}
