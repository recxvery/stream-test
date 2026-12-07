# syntax=docker/dockerfile:1

FROM golang:1.27.3-alpine AS builder

WORKDIR /src

COPY go.mod go.sum ./
RUN go mod download

COPY . .
RUN CGO_ENABLED=0 GOOS=linux go build -trimpath -ldflags="-s -w" -o /out/server ./cmd

FROM alpine:3.22

RUN apk add --no-cache ca-certificates curl \
    && addgroup -S app \
    && adduser -S -G app -u 10001 app

COPY --from=builder /out/server /usr/local/bin/server

USER app

EXPOSE 1935 8080

ENTRYPOINT ["/usr/local/bin/server"]
