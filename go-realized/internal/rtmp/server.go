package rtmp

import (
	"context"
	"fmt"
	"io"
	"log/slog"
	"net"
	"streamtest/internal/domain"
	"streamtest/internal/hub"
	"sync/atomic"
	"time"

	gortmp "github.com/yutopp/go-rtmp"
)

type Server struct {
	svc          *domain.Service
	log          *slog.Logger
	addr         string
	maxConns     int32
	active       atomic.Int32
	sessionID    atomic.Uint64
	readtTimeout time.Duration
	hub          *hub.Hub
}

func NewServer(svc *domain.Service, log *slog.Logger, addr string, maxConns int, ReadTimeout time.Duration, h *hub.Hub) *Server {
	return &Server{
		svc:          svc,
		log:          log,
		addr:         addr,
		maxConns:     int32(maxConns),
		readtTimeout: ReadTimeout,
		hub:          h,
	}
}

func (s *Server) Run(ctx context.Context) error {
	ln, err := net.Listen("tcp", s.addr)
	if err != nil {
		return fmt.Errorf("rtmp listen err: %w", err)
	}

	defer ln.Close()

	srv := gortmp.NewServer(&gortmp.ServerConfig{
		OnConnect: func(conn net.Conn) (io.ReadWriteCloser, *gortmp.ConnConfig) {
			if s.active.Add(1) > s.maxConns {
				s.active.Add(-1)
				conn.Close()
				return conn, nil
			}

			id := fmt.Sprintf("sess-%d", s.sessionID.Add(1))
			sess := NewSession(s.svc, s.log, id, s.hub)

			wrapped := &deadlineConn{
				Conn:    conn,
				timeout: s.readtTimeout,
				onClose: func() { s.active.Add(-1) },
			}

			s.log.Info("new_connection", "session_id", id, "remote", conn.RemoteAddr())

			return wrapped, &gortmp.ConnConfig{
				Handler: sess,
			}
		},
	})
	errCh := make(chan error, 1)
	go func() {
		errCh <- srv.Serve(ln)
	}()

	select {
	case <-ctx.Done():
		return srv.Close()
	case err := <-errCh:
		return err
	}
}
