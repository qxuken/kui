// Loopback-only prototype. Two user-space IPv4 stacks share a private link.
// No external addresses, network privileges, or OS packet filters.
package main

import (
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"crypto/tls"
	"crypto/x509"
	"fmt"
	"io"
	"math/big"
	"net/netip"
	"os"
	"sync/atomic"
	"time"

	quic "github.com/quic-go/quic-go"
	"gvisor.dev/gvisor/pkg/tcpip"
	"gvisor.dev/gvisor/pkg/tcpip/adapters/gonet"
	"gvisor.dev/gvisor/pkg/tcpip/link/channel"
	"gvisor.dev/gvisor/pkg/tcpip/network/ipv4"
	"gvisor.dev/gvisor/pkg/tcpip/stack"
	"gvisor.dev/gvisor/pkg/tcpip/transport/tcp"
	"gvisor.dev/gvisor/pkg/tcpip/transport/udp"
)

type endpoint struct {
	s    *stack.Stack
	wire *channel.Endpoint
	addr tcpip.FullAddress
}

func newEnd(ip string) endpoint {
	e := endpoint{stack.New(stack.Options{
		NetworkProtocols:   []stack.NetworkProtocolFactory{ipv4.NewProtocol},
		TransportProtocols: []stack.TransportProtocolFactory{tcp.NewProtocol, udp.NewProtocol},
	}), channel.New(512, 1360, ""), tcpip.FullAddress{NIC: 1, Addr: netip.MustParseAddr(ip), Port: 443}}
	if err := e.s.CreateNIC(1, e.wire); err != nil {
		panic(err)
	}
	if err := e.s.AddProtocolAddress(1, tcpip.ProtocolAddress{Protocol: ipv4.ProtocolNumber, AddressWithPrefix: netip.PrefixFrom(e.addr.Addr, 24)}, stack.AddressProperties{}); err != nil {
		panic(err)
	}
	e.s.SetRouteTable([]tcpip.Route{{Destination: netip.MustParsePrefix("192.0.2.0/24"), NIC: 1}})
	return e
}

type network struct {
	ctx    context.Context
	a, b   endpoint
	delay  time.Duration
	gate   string
	arm    atomic.Bool
	isQUIC bool
}

func (n *network) blocked() bool { _, err := os.Stat(n.gate); return err == nil }
func (n *network) forward(from, to endpoint, down bool) {
	type flight struct {
		p   *stack.PacketBuffer
		due time.Time
	}
	q := make(chan flight, 512)
	go func() {
		for x := range q {
			if n.ctx.Err() == nil {
				time.Sleep(time.Until(x.due))
				if n.ctx.Err() == nil {
					to.wire.InjectInbound(ipv4.ProtocolNumber, x.p)
				}
			}
			x.p.DecRef()
		}
	}()
	defer close(q)
	for {
		p := from.wire.ReadContext(n.ctx)
		if p == nil {
			return
		}
		size := p.Size()
		drop := n.isQUIC && n.blocked()
		if down && size >= 1000 && n.arm.CompareAndSwap(true, false) {
			drop = true
			fmt.Printf("Dropped one %d B bulk packet\n", size)
		}
		if !drop {
			q <- flight{stack.NewPacketBuffer(stack.PacketBufferOptions{Payload: p.ToBuffer()}), time.Now().Add(n.delay)}
		}
		p.DecRef()
	}
}
func identity() (*tls.Config, *tls.Config) {
	pub, key, _ := ed25519.GenerateKey(rand.Reader)
	cert := &x509.Certificate{SerialNumber: big.NewInt(1), DNSNames: []string{"localhost"}, NotBefore: time.Now().Add(-time.Hour), NotAfter: time.Now().Add(time.Hour * 24)}
	der, err := x509.CreateCertificate(rand.Reader, cert, cert, pub, key)
	if err != nil {
		panic(err)
	}
	leaf, _ := x509.ParseCertificate(der)
	roots := x509.NewCertPool()
	roots.AddCert(leaf)
	s := &tls.Config{NextProtos: []string{"kui-lab"}, MinVersion: tls.VersionTLS13, Certificates: []tls.Certificate{{Certificate: [][]byte{der}, PrivateKey: key}}}
	c := &tls.Config{NextProtos: s.NextProtos, MinVersion: tls.VersionTLS13, RootCAs: roots, ServerName: "localhost"}
	return s, c
}

type pair struct{ client, server io.ReadWriter }

func (n *network) lanes(useQUIC bool, count int) ([]pair, error) {
	server, client := identity()
	ctx, cancel := context.WithTimeout(n.ctx, 4*time.Second)
	defer cancel()
	var lanes []pair
	if useQUIC {
		l, err := gonet.DialUDP(n.b.s, &n.b.addr, nil, ipv4.ProtocolNumber)
		if err != nil {
			return nil, err
		}
		r, err := gonet.DialUDP(n.a.s, &n.a.addr, nil, ipv4.ProtocolNumber)
		if err != nil {
			return nil, err
		}
		ln, err := quic.Listen(l, server, &quic.Config{InitialPacketSize: 1300, DisablePathMTUDiscovery: true})
		if err != nil {
			return nil, err
		}
		context.AfterFunc(n.ctx, func() { l.Close(); r.Close(); ln.Close() })
		c, err := quic.Dial(ctx, r, l.LocalAddr(), client, &quic.Config{InitialPacketSize: 1300, DisablePathMTUDiscovery: true})
		if err != nil {
			return nil, err
		}
		s, err := ln.Accept(ctx)
		if err != nil {
			return nil, err
		}
		for i := 0; i < count; i++ {
			a, err := c.OpenStreamSync(ctx)
			if err != nil {
				return nil, err
			}
			if _, err = a.Write([]byte{byte(i)}); err != nil {
				return nil, err
			}
			b, err := s.AcceptStream(ctx)
			if err != nil {
				return nil, err
			}
			if _, err = io.ReadFull(b, make([]byte, 1)); err != nil {
				return nil, err
			}
			lanes = append(lanes, pair{a, b})
		}
	} else {
		ln, err := gonet.ListenTCP(n.b.s, n.b.addr, ipv4.ProtocolNumber)
		if err != nil {
			return nil, err
		}
		defer ln.Close()
		for i := 0; i < count; i++ {
			a, err := gonet.DialContextTCP(ctx, n.a.s, n.b.addr, ipv4.ProtocolNumber)
			if err != nil {
				return nil, err
			}
			b, err := ln.Accept()
			if err != nil {
				return nil, err
			}
			context.AfterFunc(n.ctx, func() { a.Close(); b.Close() })
			c, s := tls.Client(a, client), tls.Server(b, server)
			ready := make(chan error, 1)
			go func() { ready <- s.HandshakeContext(ctx) }()
			if err := c.HandshakeContext(ctx); err != nil {
				return nil, err
			}
			if err := <-ready; err != nil {
				return nil, err
			}
			lanes = append(lanes, pair{c, s})
		}
	}
	return lanes, nil
}
