package httpapi

import (
	"errors"
	"net/http"
	"time"

	"github.com/labstack/echo/v5"

	"streamtest/internal/domain"
	"streamtest/internal/hub"
)

type statusResponse struct {
	Key       string    `json:"key"`
	Status    string    `json:"status"`
	Message   string    `json:"message"`
	UpdatedAt time.Time `json:"updated_at"`
}

func NewHandler(svc *domain.Service, h *hub.Hub) *echo.Echo {
	e := echo.New()

	e.GET("/live/:key", func(c *echo.Context) error {
		key := c.Param("key")
		if len(key) > 4 && key[len(key)-4:] == ".flv" {
			key = key[:len(key)-4]
		}
		room := h.Get(key)
		if room == nil {
			return c.JSON(http.StatusNotFound, map[string]string{"error": "stream not found"})
		}

		c.Response().Header().Set("Content-Type", "video/x-flv")
		c.Response().Header().Set("Cache-Control", "no-cache")
		c.Response().WriteHeader(http.StatusOK)

		w := c.Response()
		flusher, ok := w.(http.Flusher)
		if !ok {
			return c.String(http.StatusInternalServerError, "no flusher")
		}

		ch, audio, video := room.Subscribe()
		defer room.Unsubscribe(ch)

		if err := hub.WriteFLVHeader(w); err != nil {
			return err
		}

		if audio != nil {
			_ = hub.WriteFLVTag(w, hub.Frame{Type: 8, Data: audio})
		}
		if video != nil {
			_ = hub.WriteFLVTag(w, hub.Frame{Type: 9, Data: video})
		}
		flusher.Flush()

		videoStarted := false
		for {
			select {
			case <-c.Request().Context().Done():
				return nil
			case f, ok := <-ch:
				if !ok {
					return nil
				}
				if f.Type == 9 && !videoStarted {
					if !hub.IsVideoKeyframe(f.Data) {
						continue
					}
					videoStarted = true
				}
				if err := hub.WriteFLVTag(w, f); err != nil {
					return err
				}
				flusher.Flush()
			}
		}
	})

	e.GET("/status/:key", func(c *echo.Context) error {
		key := c.Param("key")
		st, err := svc.Get(c.Request().Context(), key)
		if err != nil {
			if errors.Is(err, domain.ErrStreamNotFound) {
				return c.JSON(http.StatusNotFound, map[string]string{"error": "stream not found"})
			}
			return c.JSON(http.StatusInternalServerError, map[string]string{"error": "internal error"})
		}

		return c.JSON(http.StatusOK, statusResponse{
			Key:       st.Key,
			Status:    string(st.Status),
			Message:   st.Message,
			UpdatedAt: st.UpdatedAt,
		})
	})

	e.GET("/healthz", func(c *echo.Context) error {
		return c.String(http.StatusOK, "ok")
	})

	return e
}
