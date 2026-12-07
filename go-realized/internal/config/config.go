package config

import (
	"fmt"
	"os"
	"time"
)

type Config struct {
	RTMPAddr     string
	HTTPAddr     string
	ReadTimeout  time.Duration
	GraceTimeout time.Duration
}

func Load() (Config, error) {
	rtmpAddr := getEnv("RTMP_ADDR", ":1935")
	httpAddr := getEnv("HTTP_ADDR", ":8080")

	readTimeout, err := getPositiveDuration("RTMP_READ_TIMEOUT", 5*time.Second)
	if err != nil {
		return Config{}, err
	}

	graceTimeout, err := getPositiveDuration("GRACE_TIMEOUT", 30*time.Second)
	if err != nil {
		return Config{}, err
	}

	return Config{
		RTMPAddr:     rtmpAddr,
		HTTPAddr:     httpAddr,
		ReadTimeout:  readTimeout,
		GraceTimeout: graceTimeout,
	}, nil
}

func getEnv(key string, def string) string {
	if v := os.Getenv(key); v != "" {
		return v
	}

	return def
}

func getPositiveDuration(key string, def time.Duration) (time.Duration, error) {
	v := os.Getenv(key)
	if v == "" {
		return def, nil
	}

	d, err := time.ParseDuration(v)
	if err != nil {
		return 0, fmt.Errorf("invalid %s %q: %w", key, v, err)
	}

	if d <= 0 {
		return 0, fmt.Errorf("%s must be positive, got %s", key, v)
	}

	return d, nil
}
