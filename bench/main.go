package main

import (
	"context"
	"encoding/json"
	"flag"
	"fmt"
	"io"
	"math"
	"net"
	"net/http"
	"os"
	"sort"
	"strings"
	"sync"
	"time"
)

type streamSummary struct {
	Key         string `json:"key"`
	Viewers     int    `json:"viewers"`
	Bytes       int64  `json:"bytes"`
	Disconnects int    `json:"disconnects"`
	Stalls      int    `json:"stalls"`
}

type summary struct {
	HTTPBase        string          `json:"http_base"`
	Streams         int             `json:"streams"`
	Viewers         int             `json:"viewers"`
	SlowViewers     int             `json:"slow_viewers"`
	SlowRateKBps    float64         `json:"slow_rate_kbps"`
	DurationSeconds float64         `json:"duration_seconds"`
	ActualSeconds   float64         `json:"actual_seconds"`
	TotalBytes      int64           `json:"total_bytes"`
	ThroughputMBps  float64         `json:"throughput_mb_s"`
	ThroughputMbps  float64         `json:"throughput_mbit_s"`
	Disconnects     int             `json:"disconnects"`
	Stalls          int             `json:"stalls"`
	Reads           int64           `json:"reads"`
	P50ReadMs       float64         `json:"p50_read_ms"`
	P95ReadMs       float64         `json:"p95_read_ms"`
	P99ReadMs       float64         `json:"p99_read_ms"`
	MaxReadMs       float64         `json:"max_read_ms"`
	PerStream       []streamSummary `json:"per_stream"`
	Errors          []string        `json:"errors,omitempty"`
}

type viewerResult struct {
	key         string
	slow        bool
	bytes       int64
	reads       int64
	disconnects int
	stalls      int
	waitsUS     []int64
	err         string
}

func main() {
	httpBase := flag.String("http", "http://127.0.0.1:8080", "HTTP base URL")
	keysFlag := flag.String("keys", "", "comma-separated stream keys")
	viewers := flag.Int("viewers", 50, "viewers per stream")
	duration := flag.Duration("duration", 60*time.Second, "measurement duration")
	slow := flag.Int("slow", 0, "number of slow viewers (first slots)")
	slowRate := flag.Float64("slow-rate-kbps", 10, "slow viewer read rate, KB/s")
	out := flag.String("out", "", "output JSON file (default stdout)")
	flag.Parse()

	keys := splitKeys(*keysFlag)
	if len(keys) == 0 {
		fatalf("-keys is required")
	}
	if *viewers < 0 || *slow < 0 {
		fatalf("viewers and slow must be >= 0")
	}
	if *duration <= 0 {
		fatalf("duration must be positive")
	}
	totalViewers := len(keys) * *viewers
	if *slow > totalViewers {
		fatalf("slow (%d) exceeds total viewers (%d)", *slow, totalViewers)
	}
	if totalViewers == 0 {
		fatalf("no viewers")
	}

	client := &http.Client{
		Transport: &http.Transport{
			Proxy:                 nil,
			DialContext:           (&net.Dialer{Timeout: 10 * time.Second, KeepAlive: 30 * time.Second}).DialContext,
			MaxIdleConns:          totalViewers*2 + 16,
			MaxIdleConnsPerHost:   totalViewers*2 + 16,
			MaxConnsPerHost:       0,
			DisableCompression:    true,
			DisableKeepAlives:     false,
			ResponseHeaderTimeout: 15 * time.Second,
		},
	}

	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()

	startCh := make(chan struct{})
	results := make(chan viewerResult, totalViewers)
	var readyWg sync.WaitGroup
	readyWg.Add(totalViewers)

	slowSlot := 0
	for _, key := range keys {
		for i := 0; i < *viewers; i++ {
			isSlow := slowSlot < *slow
			slowSlot++
			go func(key string, isSlow bool) {
				readyWg.Done()
				<-startCh
				results <- runViewer(ctx, client, *httpBase, key, isSlow, *slowRate)
			}(key, isSlow)
		}
	}

	readyWg.Wait()
	startedAt := time.Now()
	close(startCh)
	time.Sleep(*duration)
	cancel()

	all := make([]viewerResult, 0, totalViewers)
	waitTimeout := time.NewTimer(20 * time.Second)
	defer waitTimeout.Stop()
collect:
	for len(all) < totalViewers {
		select {
		case r := <-results:
			all = append(all, r)
		case <-waitTimeout.C:
			fmt.Fprintf(os.Stderr, "warning: %d/%d viewers did not report in time\n", totalViewers-len(all), totalViewers)
			break collect
		}
	}
	actual := time.Since(startedAt).Seconds()

	s := summarize(all, *httpBase, len(keys), *viewers, *slow, *slowRate, *duration, actual)
	data, err := json.MarshalIndent(s, "", "  ")
	if err != nil {
		fatalf("marshal: %v", err)
	}
	data = append(data, '\n')
	if *out != "" {
		if err := os.WriteFile(*out, data, 0o644); err != nil {
			fatalf("write %s: %v", *out, err)
		}
	}
	_, _ = os.Stdout.Write(data)
}

func runViewer(ctx context.Context, client *http.Client, base, key string, slow bool, slowKBps float64) viewerResult {
	r := viewerResult{key: key, slow: slow}
	url := strings.TrimRight(base, "/") + "/live/" + key + ".flv"
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, url, nil)
	if err != nil {
		r.disconnects = 1
		r.err = err.Error()
		return r
	}
	req.Header.Set("User-Agent", "streamtest-bench/1.0")
	resp, err := client.Do(req)
	if err != nil {
		if ctx.Err() == nil {
			r.disconnects = 1
			r.err = err.Error()
		}
		return r
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		_, _ = io.CopyN(io.Discard, resp.Body, 512)
		r.disconnects = 1
		r.err = fmt.Sprintf("status %d", resp.StatusCode)
		return r
	}

	bufSize := 64 * 1024
	if slow {
		bufSize = 4096
	}
	buf := make([]byte, bufSize)
	var firstByteAt time.Time
	firstRead := true
	for {
		readStart := time.Now()
		n, readErr := resp.Body.Read(buf)
		waited := time.Since(readStart)
		if n > 0 {
			r.bytes += int64(n)
			r.reads++
			if firstByteAt.IsZero() {
				firstByteAt = time.Now()
			}
			// First read covers headers/time-to-first-byte; also skip a short
			// warm-up window so waiting for the first keyframe is not counted
			// as a server stall.
			if !firstRead && time.Since(firstByteAt) > 2*time.Second {
				r.waitsUS = append(r.waitsUS, waited.Microseconds())
				if waited > time.Second {
					r.stalls++
				}
			}
			firstRead = false
			if slow && slowKBps > 0 {
				delay := time.Duration(float64(n) / (slowKBps * 1024) * float64(time.Second))
				if delay > 0 {
					t := time.NewTimer(delay)
					select {
					case <-t.C:
					case <-ctx.Done():
						t.Stop()
						return r
					}
				}
			}
		}
		if readErr != nil {
			if ctx.Err() == nil {
				r.disconnects = 1
				r.err = readErr.Error()
			}
			return r
		}
	}
}

func summarize(all []viewerResult, base string, streams, viewers, slow int, slowRate float64, requested time.Duration, actual float64) summary {
	s := summary{
		HTTPBase:        base,
		Streams:         streams,
		Viewers:         streams * viewers,
		SlowViewers:     slow,
		SlowRateKBps:    slowRate,
		DurationSeconds: requested.Seconds(),
		ActualSeconds:   actual,
	}
	perKey := make(map[string]*streamSummary)
	var waits []int64
	seenErr := make(map[string]struct{})
	for _, r := range all {
		s.TotalBytes += r.bytes
		s.Disconnects += r.disconnects
		s.Stalls += r.stalls
		s.Reads += r.reads
		waits = append(waits, r.waitsUS...)
		ks := perKey[r.key]
		if ks == nil {
			ks = &streamSummary{Key: r.key}
			perKey[r.key] = ks
		}
		ks.Viewers++
		ks.Bytes += r.bytes
		ks.Disconnects += r.disconnects
		ks.Stalls += r.stalls
		if r.err != "" {
			msg := r.err
			if len(msg) > 160 {
				msg = msg[:160]
			}
			if _, ok := seenErr[msg]; !ok && len(seenErr) < 8 {
				seenErr[msg] = struct{}{}
				s.Errors = append(s.Errors, msg)
			}
		}
	}
	if actual > 0 {
		s.ThroughputMBps = float64(s.TotalBytes) / actual / 1e6
		s.ThroughputMbps = s.ThroughputMBps * 8
	}
	sort.Slice(waits, func(i, j int) bool { return waits[i] < waits[j] })
	s.P50ReadMs = percentile(waits, 50)
	s.P95ReadMs = percentile(waits, 95)
	s.P99ReadMs = percentile(waits, 99)
	if len(waits) > 0 {
		s.MaxReadMs = float64(waits[len(waits)-1]) / 1000
	}
	keys := make([]string, 0, len(perKey))
	for k := range perKey {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	for _, k := range keys {
		s.PerStream = append(s.PerStream, *perKey[k])
	}
	return s
}

func percentile(sortedUS []int64, p float64) float64 {
	if len(sortedUS) == 0 {
		return 0
	}
	idx := int(math.Ceil(p/100*float64(len(sortedUS)))) - 1
	if idx < 0 {
		idx = 0
	}
	if idx >= len(sortedUS) {
		idx = len(sortedUS) - 1
	}
	return float64(sortedUS[idx]) / 1000
}

func splitKeys(v string) []string {
	var out []string
	for _, p := range strings.Split(v, ",") {
		p = strings.TrimSpace(p)
		if p != "" {
			out = append(out, p)
		}
	}
	return out
}

func fatalf(format string, args ...any) {
	fmt.Fprintf(os.Stderr, format+"\n", args...)
	os.Exit(2)
}
