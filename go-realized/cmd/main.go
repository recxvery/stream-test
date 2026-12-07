package main

import (
	"context"
	"errors"
	"log/slog"
	"os"
	"os/signal"
	"syscall"
	"time"

	"github.com/labstack/echo/v5"
	"golang.org/x/sync/errgroup"

	"streamtest/internal/config"
	"streamtest/internal/domain"
	"streamtest/internal/hub"
	"streamtest/internal/repository"
	"streamtest/internal/rtmp"
	httpapi "streamtest/internal/transport/http_api"
)

func logLevel() slog.Level {
	var level slog.Level
	if v := os.Getenv("LOG_LEVEL"); v != "" {
		if err := level.UnmarshalText([]byte(v)); err == nil {
			return level
		}
	}
	return slog.LevelInfo
}

func main() {
	log := slog.New(slog.NewJSONHandler(os.Stdout, &slog.HandlerOptions{Level: logLevel()}))

	cfg, err := config.Load()
	if err != nil {
		log.Error("config log failed", "err", err)
		os.Exit(1)
	}

	repo := repository.NewMemory()
	svc := domain.NewService(repo, log, cfg.GraceTimeout)
	h := hub.NewHub()

	rtmpSrv := rtmp.NewServer(svc, log, cfg.RTMPAddr, 1000, cfg.ReadTimeout, h)
	e := httpapi.NewHandler(svc, h)

	ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGINT, syscall.SIGTERM)
	defer stop()

	g, gctx := errgroup.WithContext(ctx)

	g.Go(func() error {
		log.Info("rtmp starting", "addr", cfg.RTMPAddr)
		return rtmpSrv.Run(gctx)
	})

	g.Go(func() error {
		log.Info("http starting", "addr", cfg.HTTPAddr)
		sc := echo.StartConfig{
			Address:         cfg.HTTPAddr,
			GracefulTimeout: 10 * time.Second,
		}
		return sc.Start(gctx, e)
	})

	<-gctx.Done()
	log.Info("signal received, shutting down")

	if err := g.Wait(); err != nil && !errors.Is(err, context.Canceled) {
		log.Error("shutdown error", "err", err)
	}
	log.Info("stopped")
}
