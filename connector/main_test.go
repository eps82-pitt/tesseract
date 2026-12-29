package main

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"tailscale.com/client/tailscale/apitype"
	"tailscale.com/tailcfg"
)

func TestOnlyTailscaleSaysWhoIsAsking(t *testing.T) {
	var seen *http.Request
	page := httptest.NewServer(http.HandlerFunc(func(_ http.ResponseWriter, r *http.Request) { seen = r }))
	defer page.Close()
	ask := func(node *tailcfg.Node, err error) int {
		seen = nil
		who := func(context.Context, string) (*apitype.WhoIsResponse, error) {
			return &apitype.WhoIsResponse{Node: node, UserProfile: &tailcfg.UserProfile{LoginName: "me@example.com"}}, err
		}
		r := httptest.NewRequest("POST", "https://tesseract.a.ts.net/call?key=1", strings.NewReader("{}"))
		r.Header["tailscale_user_login"] = []string{"other"}
		r.Header.Set("Tailscale-User-Login", "other")
		r.Header.Set("Origin", "https://tesseract.a.ts.net")
		w := httptest.NewRecorder()
		proxy(strings.TrimPrefix(page.URL, "http://"), who).ServeHTTP(w, r)
		return w.Code
	}
	if ask(&tailcfg.Node{}, nil) != 200 || seen.Host != "tesseract.a.ts.net" || seen.Header.Get("Origin") != "https://tesseract.a.ts.net" || seen.URL.RawQuery != "key=1" {
		t.Fatal("not passed on as it was", seen)
	}
	if got := seen.Header.Values("Tailscale-User-Login"); len(got) != 1 || got[0] != "me@example.com" || len(seen.Header["Tailscale_user_login"]) != 0 {
		t.Fatal("wrong login", seen.Header)
	}
	if ask(&tailcfg.Node{Tags: []string{"tag:x"}}, nil) != 403 || seen != nil || ask(nil, errors.New("unknown")) != 403 || seen != nil {
		t.Fatal("a device without a user got in")
	}
	if ask(&tailcfg.Node{Hostinfo: (&tailcfg.Hostinfo{ShareeNode: true}).View()}, nil) != 403 || seen != nil {
		t.Fatal("somebody it was shared with got in")
	}
}
