package hub

import (
	"sync"
)

const SubscriberQueueCapacity = 256

type Frame struct {
	Timestamp uint32
	Type      byte
	Data      []byte
}

func IsAACSequenceHeader(data []byte) bool {
	return len(data) >= 2 && data[0]>>4 == 10 && data[1] == 0
}

func IsAVCSequenceHeader(data []byte) bool {
	return len(data) >= 2 && data[0] == 0x17 && data[1] == 0
}

func IsVideoKeyframe(data []byte) bool {
	return len(data) >= 2 && data[0] == 0x17 && data[1] == 1
}

type Room struct {
	mu          sync.RWMutex
	subscribers map[chan Frame]struct{}
	audioSeq    []byte
	videoSeq    []byte
}

func NewRoom() *Room {
	return &Room{
		subscribers: make(map[chan Frame]struct{}),
	}
}

func (r *Room) Subscribe() (ch chan Frame, audio, video []byte) {
	r.mu.Lock()
	defer r.mu.Unlock()

	ch = make(chan Frame, SubscriberQueueCapacity)
	r.subscribers[ch] = struct{}{}
	return ch, r.audioSeq, r.videoSeq
}

func (r *Room) Unsubscribe(ch chan Frame) {
	r.mu.Lock()
	delete(r.subscribers, ch)
	close(ch)
	r.mu.Unlock()
}

func (r *Room) Broadcast(f Frame) {
	r.mu.Lock()
	defer r.mu.Unlock()

	if r.audioSeq == nil && f.Type == 8 && IsAACSequenceHeader(f.Data) {
		r.audioSeq = append([]byte(nil), f.Data...)
	}
	if r.videoSeq == nil && f.Type == 9 && IsAVCSequenceHeader(f.Data) {
		r.videoSeq = append([]byte(nil), f.Data...)
	}

	for ch := range r.subscribers {
		select {
		case ch <- f:
		default:
		}
	}
}

type Hub struct {
	mu    sync.RWMutex
	rooms map[string]*Room
}

func NewHub() *Hub {
	return &Hub{rooms: make(map[string]*Room)}
}

func (h *Hub) Get(key string) *Room {
	h.mu.RLock()
	defer h.mu.RUnlock()
	return h.rooms[key]
}

func (h *Hub) GetOrCreate(key string) *Room {
	h.mu.Lock()
	defer h.mu.Unlock()
	if r, ok := h.rooms[key]; ok {
		return r
	}
	r := NewRoom()
	h.rooms[key] = r
	return r
}
