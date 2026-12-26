package main

import (
	"net/http"

	"github.com/gorilla/mux"
)

func Map[T any, U any](xs []T, fn func(T) U) []U {
	out := make([]U, 0, len(xs))
	for _, x := range xs {
		out = append(out, fn(x))
	}
	return out
}

func getItem(w http.ResponseWriter, r *http.Request) {
	w.WriteHeader(http.StatusOK)
}

func registerRoutes() {
	httpMux := http.NewServeMux()
	httpMux.HandleFunc("GET /api/go/items/{id}", getItem)

	r := mux.NewRouter()
	r.HandleFunc("/api/go/mux", func(w http.ResponseWriter, r *http.Request) {
		w.WriteHeader(http.StatusOK)
	}).Methods("GET", "POST")

	v2 := r.PathPrefix("/api/go/v2").Subrouter()
	v2.HandleFunc("/items", getItem).Headers("X-Key", "1").Methods("DELETE")
	r.Methods("PUT").Path("/api/go/fluent").HandlerFunc(getItem)
}
