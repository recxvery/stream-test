package domain

import (
	"context"
	"errors"
	"log/slog"
	"sync"
	"time"
)

// Storage repository
type StreamRepository interface {
	Get(ctx context.Context, key string) (*Stream, error)
	Save(ctx context.Context, s *Stream) error
}

// bussiness-logic
type Service struct {
	repo   StreamRepository
	mu     sync.Mutex             //один мьютекс на все ключи. для задания норм
	timers map[string]*time.Timer //grace-таймеры по ключу
	log    *slog.Logger           //здесь используем s.log вместо дефолтного.так как он удобен джсон и предоставляет возможность логгировать в формате ключ-значение
	grace  time.Duration          //сколько держим interrupted перед оффлайном
}

func NewService(repo StreamRepository, log *slog.Logger, grace time.Duration) *Service {
	return &Service{
		repo:   repo,
		log:    log,
		grace:  grace,
		timers: make(map[string]*time.Timer),
	}
}

// publish вызывается при успешном команде publish, создаёт стрим если его нет в live и перехватывает(новая сессия заменяет старую)
func (s *Service) Publish(ctx context.Context, key, sessionID string) error {
	s.mu.Lock()
	defer s.mu.Unlock()

	st, err := s.repo.Get(ctx, key)
	if err != nil && !errors.Is(err, ErrStreamNotFound) {
		return err
	}

	if st == nil {
		st = NewStream(key)
	}

	st.SessionID = sessionID
	st.SetLive()
	// if err := st.SetLive(); err != nil {
	// 	s.log.Warn("publish rejected", "key", key, "status", st.Status, "err", err)
	// 	return err
	// }

	if err := s.repo.Save(ctx, st); err != nil {
		return err
	}

	//отменяем старый grace-timer если он уже был
	if t, ok := s.timers[key]; ok {
		t.Stop()
		delete(s.timers, key)
	}

	s.log.Info("stream live", "key", key, "session ID", sessionID)
	return nil
}

// Disconnect вызыывается при аварийном обрыве(таймаут чтения, EOF/RST)
// только для лайв статуса
func (s *Service) Disconnect(ctx context.Context, key, sessionID string) error {
	s.mu.Lock()
	defer s.mu.Unlock()

	st, err := s.repo.Get(ctx, key)
	if err != nil {
		return err
	}

	//игнорируем если это уже не наша сессия
	if st.SessionID != sessionID {
		s.log.Debug("disconnect ignored", "key", key, "got", sessionID, "want", st.SessionID)
		return nil
	}

	if st.Status != StatusLive {
		return nil
	}

	st.SetInterrupted()
	// if err := st.SetInterrupted(); err != nil {
	// 	//не в лайве - не делаем ничего
	// 	s.log.Debug("disconnect ignored", "key", key, "status", st.Status)
	// 	return nil
	// }

	if err := s.repo.Save(ctx, st); err != nil {
		return err
	}
	s.log.Info("stream interrupted", "key", key, "reason", "connection lost")

	if old, ok := s.timers[key]; ok {
		old.Stop()
	}

	s.timers[key] = time.AfterFunc(s.grace, func() {
		s.graceExpired(key, sessionID)
	})

	return nil
}

func (s *Service) graceExpired(key, sessionID string) {
	s.mu.Lock()
	defer s.mu.Unlock()

	st, err := s.repo.Get(context.Background(), key)

	if err != nil || st.SessionID != sessionID || st.Status != StatusInterrupted {
		return //уже переподключились статус не изменился
	}

	st.SetOffline()
	delete(s.timers, key)
	s.log.Info("stream offline after grace", "key", key, "sessionID", sessionID)
	_ = s.repo.Save(context.Background(), st)
}

// Только при штатной команде завершения. Всегда переводит в offline в независимости от статуса и отменяет grace timer
func (s *Service) Unpublish(ctx context.Context, key, sessionID string) error {
	s.mu.Lock()
	defer s.mu.Unlock()

	st, err := s.repo.Get(ctx, key)
	if err != nil {
		return err
	}

	if st.SessionID != "" && st.SessionID != sessionID {
		s.log.Info("unpublish ignored, session mismatch", "key", key)
		return nil
	}

	if t, ok := s.timers[key]; ok {
		t.Stop()
		delete(s.timers, key)
	}

	st.SessionID = ""

	st.SetOffline()

	s.log.Info("stream offline", "key", key, "reason", "graceful")
	return s.repo.Save(ctx, st)
}

// Get - for HTTP. просто
func (s *Service) Get(ctx context.Context, key string) (*Stream, error) {
	return s.repo.Get(ctx, key)
}
