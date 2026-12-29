// Lets the user's own devices reach Tesseract's phone page, without installing Tailscale on this computer.
// It says what happens on stdout, one JSON object per line, and ends when stdin closes.
package main

import (
	"context"
	"encoding/json"
	"flag"
	"io"
	"log"
	"net/http"
	"net/http/httputil"
	"net/url"
	"os"
	"strings"
	"time"

	"tailscale.com/client/tailscale/apitype"
	"tailscale.com/envknob"
	"tailscale.com/ipn"
	"tailscale.com/net/netns"
	"tailscale.com/tailcfg"
	"tailscale.com/tsnet"
)

type state struct {
	State string `json:"state"`
	Link  string `json:"link,omitempty"`
	Host  string `json:"host,omitempty"`
	Error string `json:"error,omitempty"`
}

var last state

func say(now state) {
	if now != last {
		last = now
		json.NewEncoder(os.Stdout).Encode(now)
	}
}
func fail(err error) {
	say(state{State: "error", Error: err.Error()})
	os.Exit(1)
}

type whoIs func(ctx context.Context, addr string) (*apitype.WhoIsResponse, error)

// proxy passes requests on and says who sent them.
func proxy(to string, who whoIs) http.Handler {
	pass := &httputil.ReverseProxy{
		Rewrite: func(r *httputil.ProxyRequest) {
			r.SetURL(&url.URL{Scheme: "http", Host: to})
			r.Out.Host = r.In.Host
			for name := range r.Out.Header {
				// Some servers read an underscore as a hyphen.
				if strings.HasPrefix(strings.ReplaceAll(strings.ToLower(name), "_", "-"), "tailscale-") {
					delete(r.Out.Header, name)
				}
			}
			r.Out.Header.Set("Tailscale-User-Login", r.In.Context().Value(login{}).(string))
		},
		ErrorLog: log.New(io.Discard, "", 0),
	}
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		from, err := who(r.Context(), r.RemoteAddr)
		// A tagged device belongs to nobody, and a sharee is somebody else this computer was shared with.
		if err != nil || from.Node == nil || from.Node.IsTagged() || from.Node.Hostinfo.Valid() && from.Node.Hostinfo.ShareeNode() || from.UserProfile == nil || from.UserProfile.LoginName == "" {
			http.Error(w, "Sign in to Tailscale with your own account.", http.StatusForbidden)
			return
		}
		pass.ServeHTTP(w, r.WithContext(context.WithValue(r.Context(), login{}, from.UserProfile.LoginName)))
	})
}

type login struct{}

func main() {
	dir := flag.String("dir", "", "folder for the sign-in")
	to := flag.String("to", "", "address of the page on this computer")
	flag.Parse()
	go func() {
		io.Copy(io.Discard, os.Stdin)
		os.Exit(0)
	}()
	log.SetOutput(io.Discard)
	// Otherwise its logs go to Tailscale.
	envknob.SetNoLogsNoSupport()
	quiet := func(string, ...any) {}
	// Follow the computer's own route: a VPN blocks connections tied to the network card.
	netns.SetEnabled(false)
	server := &tsnet.Server{Dir: *dir, Hostname: "tesseract", Logf: quiet, UserLogf: quiet}
	say(state{State: "starting"})
	if err := server.Start(); err != nil {
		fail(err)
	}
	client, err := server.LocalClient()
	if err != nil {
		fail(err)
	}
	ctx := context.Background()
	listening, asked := false, time.Now()
	for ; ; time.Sleep(time.Second) {
		status, err := client.StatusWithoutPeers(ctx)
		if err != nil {
			fail(err)
		}
		switch status.BackendState {
		case ipn.NeedsLogin.String():
			// A sign-in that ran out does not ask again by itself.
			if status.AuthURL != "" {
				say(state{State: "signin", Link: status.AuthURL})
			} else if time.Since(asked) > 10*time.Second {
				asked = time.Now()
				client.StartLoginInteractive(ctx)
			}
			continue
		case ipn.NeedsMachineAuth.String():
			say(state{State: "approve", Link: "https://login.tailscale.com/admin/machines"})
			continue
		case ipn.Running.String():
		default:
			continue
		}
		if status.CurrentTailnet == nil || !status.CurrentTailnet.MagicDNSEnabled {
			say(state{State: "https", Link: "https://login.tailscale.com/admin/dns"})
			continue
		}
		if len(status.CertDomains) == 0 {
			if last.State != "https" {
				say(state{State: "https", Link: allow(ctx, client.QueryFeature)})
			}
			continue
		}
		host := status.CertDomains[0]
		if last.State != "ready" {
			// The first certificate takes a while, and the phone should not wait for it.
			say(state{State: "certificate"})
			if _, _, err := client.CertPair(ctx, host); err != nil {
				fail(err)
			}
		}
		if !listening {
			listener, err := server.ListenTLS("tcp", ":443")
			if err != nil {
				fail(err)
			}
			listening = true
			web := &http.Server{Handler: proxy(*to, client.WhoIs), ReadHeaderTimeout: 10 * time.Second, ErrorLog: log.New(io.Discard, "", 0)}
			go func() { fail(web.Serve(listener)) }()
		}
		say(state{State: "ready", Host: strings.ToLower(host)})
	}
}

// allow asks Tailscale where the user can turn on secure pages.
func allow(ctx context.Context, query func(context.Context, string) (*tailcfg.QueryFeatureResponse, error)) string {
	if answer, err := query(ctx, "serve"); err == nil && answer.URL != "" {
		return answer.URL
	}
	return "https://login.tailscale.com/admin/dns"
}
