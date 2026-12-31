package main

import "testing"

func TestFetchLane(t *testing.T) {
	for payload, want := range map[string]bool{
		`{"Fetch":{"index":1}}`:       true,
		"KMB1\x81\xa5Fetch\x84":       true,
		`{"Invoke":{"text":"Fetch"}}`: false,
		"KMB1\x81\xa6Invoke":          false,
		"KMB1":                        false,
	} {
		if isFetch([]byte(payload)) != want {
			t.Errorf("wrong lane for %q", payload)
		}
	}
}
