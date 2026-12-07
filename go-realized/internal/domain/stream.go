package domain

import (
	"errors"
	"time"
)

type Status string

const (
	StatusLive Status = "live"

	StatusInterrupted Status = "interrupted"

	StatusOffline Status = "offline"
)

type Stream struct {
	Key       string
	Status    Status
	Message   string
	SessionID string
	UpdatedAt time.Time
}

func NewStream(key string) *Stream {
	return &Stream{
		Key:       key,
		Status:    StatusOffline,
		Message:   "Эфир завершён",
		UpdatedAt: time.Now().UTC(),
		SessionID: "",
	}
}

var (
	ErrInvalidTransition = errors.New("invalid status transition")
	ErrStreamNotFound    = errors.New("stream not found")
	ErrInvalidStream     = errors.New("invalid stream")
)

func (s *Stream) SetLive() {

	s.Status = StatusLive
	s.Message = "В эфире"
	s.UpdatedAt = time.Now().UTC()
}

func (s *Stream) SetInterrupted() error {
	if s.Status != StatusLive {
		return ErrInvalidTransition
	}

	s.Status = StatusInterrupted
	s.Message = "Стример скоро придёт"
	s.UpdatedAt = time.Now().UTC()
	return nil
}

func (s *Stream) SetOffline() {
	s.Status = StatusOffline
	s.Message = "Эфир завершён"
	s.UpdatedAt = time.Now().UTC()

}
