package rtmp

import (
	"context"
	"io"
	"log/slog"
	"streamtest/internal/domain"
	"streamtest/internal/hub"

	gortmp "github.com/yutopp/go-rtmp"
	rtmpmsg "github.com/yutopp/go-rtmp/message"
)

type Session struct {
	gortmp.DefaultHandler

	svc       *domain.Service
	log       *slog.Logger
	sessionID string
	streamKey string
	hub       *hub.Hub
}

// var _ gortmp.Handler = (*Session)(nil)

func NewSession(svc *domain.Service, log *slog.Logger, sessionID string, h *hub.Hub) *Session {
	return &Session{
		svc:       svc,
		log:       log,
		sessionID: sessionID,
		hub:       h,
	}
}

func (s *Session) OnPublish(_ *gortmp.StreamContext, _ uint32, cmd *rtmpmsg.NetStreamPublish) error {
	key := cmd.PublishingName
	if err := s.svc.Publish(context.Background(), key, s.sessionID); err != nil {
		return err
	}
	s.streamKey = key
	s.hub.GetOrCreate(key)
	s.log.Info("publish", "key", key, "session_id", s.sessionID)
	return nil
}

func (s *Session) OnDeleteStream(_ uint32, cmd *rtmpmsg.NetStreamDeleteStream) error {
	if s.streamKey == "" {
		return nil
	}
	s.log.Info("deleteStream", "key", s.streamKey, "session_id", s.sessionID)
	key := s.streamKey
	s.streamKey = ""
	return s.svc.Unpublish(context.Background(), key, s.sessionID)
}

func (s *Session) OnFCUnpublish(_ uint32, cmd *rtmpmsg.NetStreamFCUnpublish) error {
	if s.streamKey == "" {
		return nil
	}
	s.log.Info("FCUnpublish", "key", s.streamKey, "session_id", s.sessionID)
	key := s.streamKey
	s.streamKey = ""
	return s.svc.Unpublish(context.Background(), key, s.sessionID)
}

func (s *Session) OnClose() {
	if s.streamKey == "" {
		return
	}

	s.log.Info("connection closed", "key", s.streamKey, "session_id", s.sessionID)
	_ = s.svc.Disconnect(context.Background(), s.streamKey, s.sessionID)
}

func (s *Session) OnAudio(timestamp uint32, payload io.Reader) error {
	if s.streamKey == "" || s.hub == nil {
		return nil
	}
	data, err := io.ReadAll(payload)
	if err != nil {
		return err
	}
	s.log.Debug("frame", "type", 8, "key", s.streamKey, "bytes", len(data))
	room := s.hub.GetOrCreate(s.streamKey)
	room.Broadcast(hub.Frame{
		Timestamp: timestamp,
		Type:      8,
		Data:      data,
	})
	return nil
}

func (s *Session) OnVideo(timestamp uint32, payload io.Reader) error {
	if s.streamKey == "" || s.hub == nil {
		return nil
	}
	data, err := io.ReadAll(payload)
	if err != nil {
		return err
	}

	s.log.Debug("frame", "type", 9, "key", s.streamKey, "bytes", len(data))
	room := s.hub.GetOrCreate(s.streamKey)
	room.Broadcast(hub.Frame{
		Timestamp: timestamp,
		Type:      9,
		Data:      data,
	})
	return nil
}
