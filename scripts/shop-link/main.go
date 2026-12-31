package main

import (
	"bytes"
	"context"
	"encoding/binary"
	"flag"
	"fmt"
	"io"
	"net"
	"os"
	"sync"
	"time"
)

var port = flag.Int("host", 0, "loopback shop port")
var tcpOnly = flag.Bool("tcp", false, "start on TLS/TCP")
var single = flag.Bool("single", false, "put both traffic classes on the same stream")
var gate = flag.String("gate", "", "simulated UDP outage marker")
var delay = flag.Duration("delay", 20*time.Millisecond, "IP one-way delay")
var loss = flag.Bool("loss", false, "drop the first large font packet")

// DOC1 uses externally tagged requests in JSON or named MessagePack.
// KMB1 is followed by a single-entry map and a five-byte string key.
func isFetch(payload []byte) bool {
	return bytes.HasPrefix(payload, []byte(`{"Fetch":`)) ||
		bytes.HasPrefix(payload, []byte("KMB1\x81\xa5Fetch"))
}

func record(src io.Reader) ([]byte, error) {
	var size [4]byte
	if _, err := io.ReadFull(src, size[:]); err != nil {
		return nil, err
	}
	n := binary.LittleEndian.Uint32(size[:])
	if n == 0 || n > 16<<20 {
		return nil, fmt.Errorf("bad record length %d", n)
	}
	b := make([]byte, n+4)
	copy(b, size[:])
	_, err := io.ReadFull(src, b[4:])
	return b, err
}

// Two independent ordered paths, one DOC1 session at each end. Reassemble
// only complete records. Never hold a merge lock while waiting for input.
func (n *network) bridge(left, right net.Conn, lanes []pair, down bool, cancel context.CancelFunc) {
	var mu sync.Mutex
	for _, p := range lanes {
		input := p.server
		if down {
			input = p.client
		}
		go func() {
			defer cancel()
			for {
				frame, err := record(input)
				if err != nil {
					return
				}
				mu.Lock()
				_, err = right.Write(frame)
				mu.Unlock()
				if err != nil {
					return
				}
			}
		}()
	}
	go func() {
		defer cancel()
		armed := false
		for {
			frame, err := record(left)
			if err != nil {
				return
			}
			bulk := isFetch(frame[4:])
			if down {
				bulk = bytes.HasPrefix(frame[4:], []byte("KAR1"))
				if *loss && bulk && len(frame) > 4000 && !armed {
					armed = true
					n.arm.Store(true)
				}
			}
			idx := 0
			if bulk && len(lanes) == 2 {
				idx = 1
			}
			output := lanes[idx].client
			if down {
				output = lanes[idx].server
			}
			if _, err = output.Write(frame); err != nil {
				return
			}
		}
	}()
}
func serve(viewer net.Conn) error {
	defer viewer.Close()
	var version [8]byte
	if _, err := io.ReadFull(viewer, version[:]); err != nil {
		return err
	}
	if string(version[:]) != "KUI-DOC1" {
		return fmt.Errorf("expected KUI-DOC1")
	}
	ctx, cancel := context.WithCancel(context.Background())
	n := &network{ctx: ctx, a: newEnd("192.0.2.1"), b: newEnd("192.0.2.2"), delay: *delay, gate: *gate}
	defer func() { cancel(); n.a.s.Close(); n.b.s.Close(); n.a.wire.Close(); n.b.wire.Close() }()
	q := !*tcpOnly && !n.blocked()
	n.isQUIC = q
	go n.forward(n.a, n.b, false)
	go n.forward(n.b, n.a, true)
	count := 2
	if *single {
		count = 1
	}
	lanes, err := n.lanes(q, count)
	if err != nil {
		return err
	}
	host, err := net.Dial("tcp", fmt.Sprintf("127.0.0.1:%d", *port))
	if err != nil {
		return err
	}
	defer host.Close()
	if _, err = host.Write(version[:]); err != nil {
		return err
	}
	tag := "T"
	if q {
		tag = "Q"
	}
	if _, err = viewer.Write([]byte(tag)); err != nil {
		return err
	}
	fmt.Printf("%s ready, %d paths, %v one way\n", tag, count, n.delay)
	n.bridge(viewer, host, lanes, false, cancel)
	n.bridge(host, viewer, lanes, true, cancel)
	if !q && !*tcpOnly {
		go func() {
			for ctx.Err() == nil && n.blocked() {
				time.Sleep(time.Millisecond * 100)
			}
			cancel()
		}()
	}
	<-ctx.Done()
	return nil
}
func main() {
	flag.Parse()
	if *port <= 0 || *port > 65535 {
		flag.Usage()
		os.Exit(2)
	}
	s, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		panic(err)
	}
	fmt.Println("Bridge", s.Addr())
	for {
		c, err := s.Accept()
		if err != nil {
			return
		}
		go func() {
			if err := serve(c); err != nil {
				fmt.Fprintln(os.Stderr, err)
			}
		}()
	}
}
