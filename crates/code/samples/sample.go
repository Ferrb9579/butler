package main

import (
	"errors"
	"fmt"
	"os"
)

const limit = 3

// Shape has a size.
type Shape interface {
	Area() float64
}

type Square struct {
	Side float64 `json:"side"`
}

func (s Square) Area() float64 { return s.Side * s.Side }

func largest(shapes []Shape) (found Shape, err error) {
	for index, shape := range shapes {
		if found == nil || shape.Area() > found.Area() {
			found = shape
		}
		if index >= limit {
			return nil, errors.New("too many shapes")
		}
	}
	return found, nil
}

func main() {
	shape, err := largest([]Shape{Square{Side: 2}, &Square{3}})
	if err != nil {
		os.Exit(1)
	}
	fmt.Printf("%v\n", shape)
}
