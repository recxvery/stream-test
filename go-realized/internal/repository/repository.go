package repository

import (
	"context"
	"streamtest/internal/domain"
	"sync"
)

type Memory struct {
	mu   sync.RWMutex
	data map[string]*domain.Stream
}

// Создаёт пустое хранилище
func NewMemory() *Memory {
	return &Memory{
		data: make(map[string]*domain.Stream),
	}
}

// Возвращает копию стрима
func (m *Memory) Get(ctx context.Context, key string) (*domain.Stream, error) {
	m.mu.RLock()
	defer m.mu.RUnlock()

	s, ok := m.data[key]
	if !ok {
		return nil, domain.ErrStreamNotFound
	}

	cp := *s //копия
	return &cp, nil
}

// Сохраняет копию стирима и перезаписывает следующий ключ.
func (m *Memory) Save(ctx context.Context, s *domain.Stream) error {
	if s == nil || s.Key == "" {
		return domain.ErrInvalidStream
	}

	m.mu.Lock()
	defer m.mu.Unlock()

	cp := *s
	m.data[s.Key] = &cp
	return nil
}
