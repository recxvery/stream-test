package domain

import (
	"context"
	"io"
	"log/slog"
	"os"
	"sync"
	"testing"
	"time"
)

type mockRepo struct {
	data map[string]*Stream
	mu   sync.RWMutex
}

func newMockRepo() *mockRepo {
	return &mockRepo{data: make(map[string]*Stream)}
}

func (m *mockRepo) Get(ctx context.Context, key string) (*Stream, error) {
	m.mu.RLock()
	defer m.mu.RUnlock()
	s, ok := m.data[key]
	if !ok {
		return nil, ErrStreamNotFound
	}
	cp := *s
	return &cp, nil
}

func (m *mockRepo) Save(ctx context.Context, s *Stream) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	cp := *s
	m.data[s.Key] = &cp
	return nil
}

func TestPublishDisconnectAndReconnect(t *testing.T) {
	repo := newMockRepo()
	svc := NewService(repo, slog.New(slog.NewTextHandler(os.Stdout, nil)), 50*time.Millisecond)
	ctx := context.Background()

	if err := svc.Publish(ctx, "test", "sess1"); err != nil {
		t.Fatal(err)
	}
	st, _ := svc.Get(ctx, "test")
	if st.Status != StatusLive || st.SessionID != "sess1" {
		t.Fatalf("expected live sess1, got %s %s", st.Status, st.SessionID)
	}

	if err := svc.Disconnect(ctx, "test", "sess1"); err != nil {
		t.Fatal(err)
	}
	st, _ = svc.Get(ctx, "test")
	if st.Status != StatusInterrupted || st.Message != "Стример скоро придёт" {
		t.Fatalf("expected interrupted, got %s %s", st.Status, st.Message)
	}

	if err := svc.Publish(ctx, "test", "sess2"); err != nil {
		t.Fatal(err)
	}
	st, _ = svc.Get(ctx, "test")
	if st.Status != StatusLive || st.SessionID != "sess2" {
		t.Fatalf("expected live sess2, got %s %s", st.Status, st.SessionID)
	}

	_ = svc.Disconnect(ctx, "test", "sess1")
	st, _ = svc.Get(ctx, "test")
	if st.Status != StatusLive {
		t.Fatal("old session should not interrupt new one")
	}

	time.Sleep(100 * time.Millisecond)
	st, _ = svc.Get(ctx, "test")
	if st.Status != StatusLive {
		t.Fatal("grace timer must be cancelled after reconnect")
	}
}

func TestGraceTimer(t *testing.T) {
	repo := newMockRepo()
	svc := NewService(repo, slog.New(slog.NewTextHandler(os.Stdout, nil)), 30*time.Millisecond)
	ctx := context.Background()

	_ = svc.Publish(ctx, "grace", "s1")
	_ = svc.Disconnect(ctx, "grace", "s1")

	time.Sleep(60 * time.Millisecond)

	st, err := svc.Get(ctx, "grace")
	if err != nil {
		t.Fatal(err)
	}
	if st.Status != StatusOffline || st.Message != "Эфир завершён" {
		t.Fatalf("expected offline after grace, got %s %s", st.Status, st.Message)
	}
}

func TestUnpublishThenDisconnect(t *testing.T) {
	repo := newMockRepo()
	svc := NewService(repo, slog.New(slog.NewTextHandler(os.Stdout, nil)), time.Second)
	ctx := context.Background()

	_ = svc.Publish(ctx, "end", "s1")
	if err := svc.Unpublish(ctx, "end", "s1"); err != nil {
		t.Fatal(err)
	}
	st, _ := svc.Get(ctx, "end")
	if st.Status != StatusOffline || st.Message != "Эфир завершён" {
		t.Fatalf("expected offline immediately, got %s", st.Status)
	}

	_ = svc.Disconnect(ctx, "end", "s1")
	st, _ = svc.Get(ctx, "end")
	if st.Status != StatusOffline {
		t.Fatal("disconnect after unpublish must not change status")
	}
}

func TestTakeoverWhileLive(t *testing.T) {
	repo := newMockRepo()
	svc := NewService(repo, slog.New(slog.NewTextHandler(os.Stdout, nil)), time.Second)
	ctx := context.Background()

	_ = svc.Publish(ctx, "take", "A")
	_ = svc.Publish(ctx, "take", "B") // перехват без обрыва

	_ = svc.Disconnect(ctx, "take", "A")

	st, _ := svc.Get(ctx, "take")
	if st.Status != StatusLive || st.SessionID != "B" {
		t.Fatalf("expected live with session B, got %s %s", st.Status, st.SessionID)
	}
}

func TestStaleUnpublishIgnored(t *testing.T) {
	repo := newMockRepo()
	svc := NewService(repo, slog.New(slog.NewTextHandler(io.Discard, nil)), time.Second)
	ctx := context.Background()

	_ = svc.Publish(ctx, "k", "A")
	_ = svc.Publish(ctx, "k", "B")

	_ = svc.Unpublish(ctx, "k", "A")

	st, err := svc.Get(ctx, "k")
	if err != nil {
		t.Fatal(err)
	}
	if st.Status != StatusLive || st.SessionID != "B" {
		t.Fatalf("stale unpublish must be ignored, got %s %s", st.Status, st.SessionID)
	}
}
